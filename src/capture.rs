use crate::{
    events::{self, Batch},
    report::{Coverage, Report, Source, clean},
    work::{Work, bounded, decode},
};
use anyhow::{Context, Result, ensure};
use chrono::{Datelike, Utc};
use std::{
    fs::{self, File},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
};

const APPLICATION: &str = "/q:*[System[(Provider[@Name='Application Error'] and EventID=1000) or (Provider[@Name='Application Hang'] and EventID=1002) or (Provider[@Name='Windows Error Reporting'] and EventID=1001) or (Provider[@Name='.NET Runtime'] and EventID=1026)]]";
const SYSTEM: &str = "/q:*[System[((Provider[@Name='Microsoft-Windows-WER-SystemErrorReporting'] or Provider[@Name='BugCheck']) and EventID=1001) or (Provider[@Name='Microsoft-Windows-Kernel-Power'] and EventID=41) or (Provider[@Name='EventLog'] and EventID=6008)]]";
const RELIABILITY: &str = r#"
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
$items = @(Get-CimInstance -ClassName Win32_ReliabilityRecords -OperationTimeoutSec 30 |
    Where-Object { $_.TimeGenerated } |
    Sort-Object TimeGenerated -Descending | Select-Object -First 1500 |
    ForEach-Object {
        $m = [string]$_.Message
        [pscustomobject]@{
            at = $_.TimeGenerated.ToUniversalTime().ToString('o')
            event = [uint32]$_.EventIdentifier
            source = [string]$_.SourceName
            product = [string]$_.ProductName
            number = [uint64]$_.RecordNumber
            message = $m.Substring(0, [Math]::Min(2048, $m.Length))
        }
    })
[Console]::Out.Write((ConvertTo-Json -InputObject $items -Depth 3 -Compress))
"#;

fn wer_file(path: &Path, source: Source) -> Result<crate::report::Event> {
    let metadata = fs::symlink_metadata(path)?;
    ensure!(
        metadata.is_file() && metadata.file_attributes() & 0x400 == 0,
        "Not a local report"
    );
    let text = decode(&bounded(File::open(path)?, 512 * 1024)?)?;
    events::wer(&text, source).context("Missing Windows report fields")
}

fn archive(source: Source, work: &Work) -> Result<Batch> {
    let key = if source == Source::UserWer {
        "LOCALAPPDATA"
    } else {
        "ProgramData"
    };
    let root = PathBuf::from(std::env::var_os(key).context("WER data folder unavailable")?)
        .join(r"Microsoft\Windows\WER");
    let mut batch = Batch::default();
    let mut unavailable = None;
    for folder in ["ReportArchive", "ReportQueue"] {
        let parent = root.join(folder);
        let entries = match fs::symlink_metadata(&parent).and_then(|info| {
            if info.file_attributes() & 0x400 != 0 {
                return Err(std::io::Error::other("Skipped a redirected WER folder"));
            }
            fs::read_dir(&parent)
        }) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                batch.skipped += 1;
                unavailable = Some(e);
                continue;
            }
        };
        let mut dirs = Vec::new();
        for (i, entry) in entries.enumerate() {
            work.check()?;
            if i == 5000 {
                batch.limited = true;
                break;
            }
            if let Ok(dir) = entry
                && let Ok(info) = dir.metadata()
                && info.is_dir()
                && info.file_attributes() & 0x400 == 0
            {
                dirs.push((info.last_write_time(), dir.path()));
            } else {
                batch.skipped += 1;
            }
        }
        dirs.sort_unstable_by_key(|d| std::cmp::Reverse(d.0));
        batch.limited |= dirs.len() > 300;
        for (_, dir) in dirs.into_iter().take(300) {
            work.check()?;
            match wer_file(&dir.join("Report.wer"), source) {
                Ok(e) => batch.events.push(e),
                Err(_) => batch.skipped += 1,
            }
        }
    }
    if batch.events.is_empty()
        && let Some(error) = unavailable
    {
        return Err(error.into());
    }
    Ok(batch)
}

fn read(source: Source, work: &Work) -> Result<Batch> {
    match source {
        Source::Application | Source::System => {
            let (log, filter, count, max) = if source == Source::Application {
                ("Application", APPLICATION, "/c:1600", 1600)
            } else {
                ("System", SYSTEM, "/c:1000", 1000)
            };
            let text = work.query(
                "wevtutil.exe",
                &[
                    "qe",
                    log,
                    filter,
                    count,
                    "/rd:true",
                    "/f:xml",
                    "/e:Events",
                    "/uni:true",
                ],
            )?;
            events::xml(&text, source, max)
        }
        Source::Reliability => events::reliability(&work.query(
            r"WindowsPowerShell\v1.0\powershell.exe",
            &[
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                RELIABILITY,
            ],
        )?),
        Source::UserWer | Source::MachineWer => archive(source, work),
    }
}

pub fn scan(work: &Work) -> Result<Report> {
    let mut report = Report::new(Utc::now());
    for (index, source) in Source::ALL.into_iter().enumerate() {
        work.step(&format!(
            "{} of 5  ·  Reading {}…",
            index + 1,
            source.name()
        ))?;
        let mut status = Coverage {
            source,
            skipped: 0,
            limited: false,
            error: None,
        };
        match read(source, work) {
            Ok(mut batch) => {
                let before = batch.events.len();
                batch
                    .events
                    .retain(|e| (1970..=9999).contains(&e.at.year()));
                status.skipped = batch.skipped + (before - batch.events.len()) as u32;
                status.limited = batch.limited;
                report.events.extend(batch.events);
            }
            Err(e) => status.error = Some(clean(&format!("{e:#}"), 1024)),
        }
        report.coverage.push(status);
    }
    work.step("Organizing records…")?;
    report.captured = Utc::now();
    report.finish()
}

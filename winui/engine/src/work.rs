use crate::report::LIMIT;
use anyhow::{Context, Result, anyhow, bail, ensure};
use std::{
    ffi::OsString,
    io::Read,
    os::windows::{ffi::OsStringExt, process::CommandExt},
    path::PathBuf,
    process::{Command, Stdio},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::System::{
    SystemInformation::GetSystemDirectoryW, Threading::CREATE_NO_WINDOW,
};

pub fn bounded(source: impl Read, limit: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    source.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= limit, "Input exceeds {} KiB", limit / 1024);
    Ok(bytes)
}

pub fn decode(bytes: &[u8]) -> Result<String> {
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.get(1) == Some(&0) {
        let (pairs, rest) = bytes.as_chunks::<2>();
        ensure!(rest.is_empty(), "Truncated Windows text");
        let words: Vec<_> = pairs.iter().copied().map(u16::from_le_bytes).collect();
        return Ok(String::from_utf16(&words)?
            .trim_start_matches('\u{feff}')
            .to_owned());
    }
    Ok(std::str::from_utf8(bytes)?
        .trim_start_matches('\u{feff}')
        .to_owned())
}

pub struct Work {
    started: Instant,
    phase: Mutex<String>,
    stopped: AtomicBool,
}

impl Default for Work {
    fn default() -> Self {
        Self {
            started: Instant::now(),
            phase: Mutex::new("Starting history scan…".into()),
            stopped: AtomicBool::new(false),
        }
    }
}

impl Work {
    pub fn cancel(&self) {
        self.stopped.store(true, Ordering::Relaxed);
    }

    pub fn cancelled(&self) -> bool {
        self.stopped.load(Ordering::Relaxed)
    }

    pub fn phase(&self) -> String {
        format!(
            "{}   ·   {} s",
            self.phase.lock().unwrap(),
            self.started.elapsed().as_secs()
        )
    }

    pub fn check(&self) -> Result<()> {
        ensure!(!self.cancelled(), "Scan cancelled.");
        ensure!(
            self.started.elapsed().as_secs() < 240,
            "Crash scan timed out. Try importing an earlier report."
        );
        Ok(())
    }

    pub fn step(&self, label: &str) -> Result<()> {
        self.check().with_context(|| label.to_owned())?;
        *self.phase.lock().unwrap() = label.to_owned();
        Ok(())
    }

    pub fn query(&self, tool: &'static str, args: &[&'static str]) -> Result<String> {
        self.check()?;
        let mut buffer = [0u16; 32768];
        let count =
            unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
        ensure!(
            (1..buffer.len()).contains(&count),
            "Cannot locate Windows system tools."
        );
        let system = PathBuf::from(OsString::from_wide(&buffer[..count]));
        let mut child = Command::new(system.join(tool))
            .args(args)
            .current_dir(&system)
            .env(
                "PSModulePath",
                system.join(r"WindowsPowerShell\v1.0\Modules"),
            )
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("Cannot start {tool}. Check Windows application policy."))?;
        let out = child.stdout.take().context("Missing output pipe")?;
        let err = child.stderr.take().context("Missing error pipe")?;
        let output = thread::spawn(move || bounded(out, LIMIT));
        let errors = thread::spawn(move || bounded(err, 65536));
        let start = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) if start.elapsed().as_secs() < 50 && self.check().is_ok() => {
                    thread::sleep(Duration::from_millis(60))
                }
                Ok(None) => break Err(anyhow!("{tool} timed out. Try opening a saved report.")),
                Err(e) => break Err(e.into()),
            }
        };
        if status.is_err() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let out = output
            .join()
            .map_err(|_| anyhow!("Cannot read tool output"))??;
        let err = errors
            .join()
            .map_err(|_| anyhow!("Cannot read tool errors"))??;
        let status = status?;
        if !status.success() {
            let detail: String = decode(&err)
                .unwrap_or_default()
                .trim()
                .chars()
                .take(300)
                .collect();
            bail!("Windows query failed ({status}). {detail}");
        }
        decode(&out)
    }
}

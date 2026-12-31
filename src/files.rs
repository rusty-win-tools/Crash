use crate::{
    report::{LIMIT, Report, Time},
    work::{Work, bounded},
};
use anyhow::{Context, Result, bail, ensure};
use rfd::FileDialog;
use std::{
    fs::File,
    io::{Read, Write},
    path::{Component, Path, PathBuf, Prefix},
};

pub struct Dump {
    pub name: String,
    pub size: u64,
    pub at: Option<Time>,
    pub fields: Vec<(&'static str, String)>,
}

fn header(name: String, size: u64, data: &[u8]) -> Result<Dump> {
    ensure!(data.len() >= 32, "The dump header is incomplete");
    let word = |offset| u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap());
    let mut dump = Dump {
        name,
        size,
        at: None,
        fields: Vec::new(),
    };
    let fields = &mut dump.fields;
    if &data[..4] == b"MDMP" {
        let streams = word(8);
        let directory = word(12);
        ensure!(
            word(4) & 0xffff == 0xa793
                && (streams == 0 || directory >= 32)
                && u64::from(directory) + u64::from(streams) * 12 <= size,
            "Invalid or truncated minidump directory"
        );
        fields.push(("Format", "Windows minidump".into()));
        fields.push(("Version", format!("0x{:08X}", word(4))));
        fields.push(("Stream count", streams.to_string()));
        fields.push(("Type flags", format!("0x{:08X}{:08X}", word(28), word(24))));
        if word(20) != 0 {
            dump.at = Time::from_timestamp(i64::from(word(20)), 0);
        }
    } else if matches!(&data[..8], b"PAGEDUMP" | b"PAGEDU64") {
        let large = &data[4..8] == b"DU64";
        let machine = if large { 48 } else { 32 };
        ensure!(
            data.len() >= machine + 12,
            "Incomplete Windows crash header"
        );
        fields.push((
            "Format",
            if large {
                "Windows 64-bit dump"
            } else {
                "Windows 32-bit dump"
            }
            .into(),
        ));
        fields.push(("Major / minor", format!("{} / {}", word(8), word(12))));
        fields.push(("Machine type", format!("0x{:04X}", word(machine))));
        fields.push(("Processor count", word(machine + 4).to_string()));
        fields.push(("Stop code", format!("0x{:08X}", word(machine + 8))));
    } else {
        bail!("Unrecognized dump. Choose a Windows minidump or PAGE crash dump.");
    }
    Ok(dump)
}

fn local_file(path: &Path) -> Result<File> {
    ensure!(
        path.is_absolute()
            && matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
            && !path.to_string_lossy()[2..].contains(':'),
        "Choose a local file on a drive, not a network or device path"
    );
    let file = File::open(path).context("Cannot open file. Check its location and permissions")?;
    ensure!(file.metadata()?.is_file(), "Choose a regular file");
    Ok(file)
}

pub fn dump(work: &Work) -> Result<Option<Dump>> {
    let Some(path) = FileDialog::new()
        .add_filter("Windows dump", &["dmp", "mdmp"])
        .pick_file()
    else {
        return Ok(None);
    };
    work.step("Reading the dump header…")?;
    let file = local_file(&path)?;
    let size = file.metadata()?.len();
    let mut data = Vec::new();
    file.take(64).read_to_end(&mut data)?;
    Ok(Some(header(
        path.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into(),
        size,
        &data,
    )?))
}

fn json(path: &Path) -> Result<()> {
    ensure!(
        path.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("json")),
        "Choose a .json Crash report"
    );
    Ok(())
}

pub fn open(work: &Work, file: Option<PathBuf>) -> Result<Option<(Report, String)>> {
    let Some(path) = file.or_else(|| {
        FileDialog::new()
            .add_filter("Crash report", &["json"])
            .pick_file()
    }) else {
        return Ok(None);
    };
    work.step("Checking Crash report…")?;
    json(&path)?;
    let report = Report::decode(&bounded(local_file(&path)?, LIMIT)?)?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    Ok(Some((report, format!("Imported · {name}"))))
}

pub fn export(work: &Work, report: &Report) -> Result<Option<String>> {
    let Some(path) = FileDialog::new()
        .set_file_name("Crash-report.json")
        .add_filter("Crash report", &["json"])
        .save_file()
    else {
        return Ok(None);
    };
    json(&path)?;
    let bytes = report.encode()?;
    work.step("Saving report…")?;
    let mut file = File::create_new(&path)
        .context("Choose a new filename in a writable folder. Existing files are never replaced")?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    Ok(Some(format!("Report saved to {}", path.display())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_header_bytes_are_needed_and_invalid_ranges_are_rejected() {
        let mut data = [0u8; 64];
        data[..4].copy_from_slice(b"MDMP");
        data[4..8].copy_from_slice(&0xa793_u32.to_le_bytes());
        data[8..12].copy_from_slice(&1_u32.to_le_bytes());
        data[12..16].copy_from_slice(&32_u32.to_le_bytes());
        data[20..24].copy_from_slice(&1234_u32.to_le_bytes());
        assert!(header("x".into(), 32, &data[..32]).is_err());
        let dump = header("x".into(), 44, &data[..32]).unwrap();
        assert_eq!(dump.at.unwrap().timestamp(), 1234);
        data[..8].copy_from_slice(b"PAGEDU64");
        data[56] = 0x9f;
        assert!(header("x".into(), 56, &data[..56]).is_err());
        assert_eq!(
            header("x".into(), 2000, &data)
                .unwrap()
                .fields
                .last()
                .unwrap()
                .1,
            "0x0000009F"
        );
        assert!(json(Path::new(r"C:\sample.dmp")).is_err());
    }
}

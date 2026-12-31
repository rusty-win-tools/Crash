use crate::{
    report::{LIMIT, Report, Time},
    work::bounded,
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{Read, Write},
    os::windows::fs::MetadataExt,
    path::{Component, Path, Prefix},
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_REPARSE_POINT, GetDriveTypeW,
};

fn local(path: &Path, extensions: &[&str]) -> Result<()> {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        bail!("Choose a file on a local drive.")
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        bail!("Network and device paths are not supported.")
    };
    ensure!(
        path.is_absolute() && !path.to_string_lossy()[2..].contains(':'),
        "Choose a local file on a drive."
    );
    ensure!(
        path.extension()
            .is_some_and(|ext| extensions.iter().any(|name| ext.eq_ignore_ascii_case(name))),
        "Choose a file with the correct extension."
    );
    let root = [letter as u16, b':' as u16, b'\\' as u16, 0];
    ensure!(
        matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3 | 5 | 6),
        "Choose a file on a local drive."
    );
    Ok(())
}

fn open(path: &Path) -> Result<File> {
    let mut current = path
        .ancestors()
        .last()
        .context("Choose a local file.")?
        .to_owned();
    for part in path.components().skip(2) {
        let Component::Normal(name) = part else {
            bail!("Choose a direct path to a local file.")
        };
        current.push(name);
        let info = std::fs::symlink_metadata(&current)?;
        ensure!(
            info.file_attributes() & (FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_REPARSE_POINT) == 0,
            "Copy the file out of links or offline folders first."
        );
    }
    let file =
        File::open(path).context("Cannot open this file. Check permissions and location.")?;
    ensure!(file.metadata()?.is_file(), "Choose a regular file.");
    Ok(file)
}

pub fn report(path: &Path) -> Result<Report> {
    local(path, &["json"])?;
    Report::decode(&bounded(open(path)?, LIMIT)?)
}

pub fn export(report: &Report, path: &Path) -> Result<()> {
    local(path, &["json"])?;
    let bytes = report.encode()?;
    let mut file = File::create_new(path).context(
        "Choose a writable folder and a new filename. Existing files are never replaced.",
    )?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    Ok(())
}

pub fn header(path: &Path) -> Result<Value> {
    local(path, &["dmp", "mdmp"])?;
    let file = open(path)?;
    let size = file.metadata()?.len();
    let mut data = Vec::new();
    file.take(64).read_to_end(&mut data)?;
    let fields = fields(&data, size)?;
    Ok(
        json!({"name":path.file_name().unwrap_or_default().to_string_lossy(), "size":size, "fields":fields}),
    )
}

fn fields(data: &[u8], size: u64) -> Result<Value> {
    ensure!(data.len() >= 32, "The dump header is incomplete.");
    let word = |offset: usize| u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap());
    match &data[..8] {
        signature if &signature[..4] == b"MDMP" => {
            let streams = word(8);
            let directory = word(12);
            ensure!(
                word(4) & 0xffff == 0xa793
                    && (streams == 0 || directory >= 32)
                    && u64::from(directory) + 12 * u64::from(streams) <= size,
                "Invalid or truncated minidump directory."
            );
            let time = (word(20) != 0)
                .then(|| Time::from_timestamp(i64::from(word(20)), 0))
                .flatten();
            Ok(json!({
                "Format":"Windows minidump", "Version":format!("0x{:08X}",word(4)),
                "Streams":streams, "Type flags":format!("0x{:08X}{:08X}",word(28),word(24)),
                "Header time (UTC)":time
            }))
        }
        b"PAGEDUMP" | b"PAGEDU64" => {
            let large = &data[..8] == b"PAGEDU64";
            let offset = if large { 48 } else { 32 };
            ensure!(
                data.len() >= offset + 12,
                "Incomplete Windows crash header."
            );
            Ok(json!({
                "Format":if large { "Windows 64-bit dump" } else { "Windows 32-bit dump" },
                "Major / minor":format!("{} / {}",word(8),word(12)),
                "Machine type":format!("0x{:04X}",word(offset)), "Processors":word(offset+4),
                "Stop code":format!("0x{:08X}",word(offset+8))
            }))
        }
        _ => bail!("Choose a Windows minidump or PAGE crash dump."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_checks_stream_ranges_without_reading_streams() {
        let mut data = [0; 32];
        data[..4].copy_from_slice(b"MDMP");
        data[4..8].copy_from_slice(&0xa793u32.to_le_bytes());
        data[8] = 1;
        data[12] = 32;
        assert!(fields(&data, 43).is_err());
        assert_eq!(fields(&data, 44).unwrap()["Streams"], 1);
    }

    #[test]
    fn page_dump_uses_architecture_specific_offsets() {
        let mut data = [0; 64];
        data[..8].copy_from_slice(b"PAGEDU64");
        data[56] = 0x9f;
        assert!(fields(&data[..59], 1024).is_err());
        assert_eq!(fields(&data, 1024).unwrap()["Stop code"], "0x0000009F");
    }
}

use anyhow::{Context, Result, ensure};
use std::{
    fs::File,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Component, Path, Prefix},
};
use windows_sys::Win32::{
    Storage::FileSystem::{
        FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
        FILE_SHARE_READ, FILE_SHARE_WRITE, GetDriveTypeW,
    },
    System::WindowsProgramming::{DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOVABLE},
};

fn regular(segment: &str) -> bool {
    let base = segment
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    !segment.ends_with([' ', '.'])
        && !matches!(
            base.as_str(),
            "CON" | "NUL" | "PRN" | "AUX" | "CONIN$" | "CONOUT$"
        )
        && !["COM", "LPT"].iter().any(|prefix| {
            base.strip_prefix(prefix).is_some_and(|n| {
                n.chars().count() == 1
                    && n.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³'))
            })
        })
}

pub fn guard(path: &Path, reading: bool) -> Result<Vec<File>> {
    let mut parts = path.components();
    let drive = match parts.next() {
        Some(Component::Prefix(p)) => match p.kind() {
            Prefix::Disk(drive) => Some(drive),
            _ => None,
        },
        _ => None,
    }
    .context("Choose a file on a local drive.")?;
    ensure!(
        crate::store::local(path)
            && path.file_name().is_some()
            && parts.next() == Some(Component::RootDir)
            && parts.all(|p| matches!(p, Component::Normal(n) if n.to_str().is_some_and(regular))),
        "Choose a regular file on a local drive."
    );
    let root = [u16::from(drive), b':' as u16, b'\\' as u16, 0];
    ensure!(
        matches!(
            unsafe { GetDriveTypeW(root.as_ptr()) },
            DRIVE_FIXED | DRIVE_REMOVABLE | DRIVE_RAMDISK
        ),
        "Choose an available local drive, not a mapped drive."
    );
    // Hold each component without delete sharing until the bounded read or create-only write ends.
    let chain: Vec<_> = path.ancestors().skip(usize::from(!reading)).collect();
    let mut guards = Vec::with_capacity(chain.len());
    for entry in chain.into_iter().rev() {
        let file = File::options()
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(
                FILE_FLAG_OPEN_REPARSE_POINT
                    | FILE_FLAG_OPEN_NO_RECALL
                    | FILE_FLAG_BACKUP_SEMANTICS,
            )
            .open(entry)
            .context("Could not open this local path.")?;
        let info = file.metadata()?;
        let skip = FILE_ATTRIBUTE_OFFLINE
            | FILE_ATTRIBUTE_REPARSE_POINT
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
            | FILE_ATTRIBUTE_RECALL_ON_OPEN;
        ensure!(
            info.file_attributes() & skip == 0
                && if entry == path {
                    info.is_file()
                } else {
                    info.is_dir()
                },
            "Choose a local file outside linked folders and cloud placeholders."
        );
        guards.push(file);
    }
    Ok(guards)
}

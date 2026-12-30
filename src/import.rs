mod logs;
mod structured;

use crate::{
    history::{MAX_BYTES, MAX_RECORDS, MAX_RUNS},
    timing::{MAX_LABEL, Run},
};
use anyhow::{Context, Result, ensure};
use std::{fs::File, io::Read, path::PathBuf};

pub const MAX_PASTE: usize = 1_048_576;

pub struct Batch {
    pub runs: Vec<Run>,
    pub origins: Vec<String>,
}

pub fn files(paths: &[PathBuf]) -> Result<Batch> {
    ensure!(
        (1..=16).contains(&paths.len()),
        "Select between 1 and 16 timing files per import"
    );
    let mut batch = Vec::new();
    let mut origins = Vec::new();
    let mut remaining = MAX_BYTES * 2;
    for path in paths {
        let load = || -> Result<(Vec<Run>, usize)> {
            let file = File::open(path)?;
            let metadata = file.metadata()?;
            ensure!(metadata.is_file(), "Choose a file, not a directory");
            let limit = remaining.min(MAX_BYTES);
            ensure!(
                metadata.len() <= limit as u64,
                "Limit: 32 MiB per file, 64 MiB per batch"
            );
            let mut bytes = Vec::new();
            file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
            ensure!(bytes.len() <= limit, "Input grew beyond the import limit");
            let len = bytes.len();
            let name = path.file_stem().unwrap_or_default().to_string_lossy();
            let fallback = &name[..name.floor_char_boundary(MAX_LABEL)];
            let text = decode(bytes)?;
            Ok((parse(&text, fallback)?, len))
        };
        let (runs, size) =
            load().with_context(|| format!("Could not import {}", path.display()))?;
        remaining -= size;
        origins.extend(std::iter::repeat_n(path.display().to_string(), runs.len()));
        batch.extend(runs);
        ensure!(
            batch.len() <= MAX_RUNS
                && batch.iter().map(|r| r.steps.len()).sum::<usize>() <= MAX_RECORDS,
            "Import fewer than {MAX_RUNS} runs and {MAX_RECORDS} steps at a time"
        );
    }
    Ok(Batch {
        runs: batch,
        origins,
    })
}

fn decode(bytes: Vec<u8>) -> Result<String> {
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        ensure!(bytes.len().is_multiple_of(2), "Incomplete UTF-16 text");
        let decode = if bytes[0] == 0xff {
            u16::from_le_bytes
        } else {
            u16::from_be_bytes
        };
        let words: Vec<_> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(decode)
            .collect();
        return String::from_utf16(&words).context("Invalid UTF-16 text");
    }
    String::from_utf8(bytes).context("Expected UTF-8 or BOM-marked UTF-16 text, not a binary log")
}

pub fn parse(text: &str, fallback: &str) -> Result<Vec<Run>> {
    let text = text.trim_start_matches('\u{feff}').trim();
    ensure!(
        !text.is_empty(),
        "Empty input. Choose a timing report or paste a complete log."
    );
    ensure!(
        !text.contains('\0'),
        "Binary data is not supported. Export a text summary instead."
    );
    let json_array = text
        .strip_prefix('[')
        .is_some_and(|tail| tail.trim_start().starts_with(['{', ']']));
    if (text.starts_with('{') || json_array) && !logs::cargo_events(text) {
        return structured::json(text, fallback);
    }
    if let Some(delimiter) = structured::delimiter(text) {
        return structured::csv(text, delimiter, fallback);
    }
    logs::parse(text, fallback).map(|r| vec![r])
}

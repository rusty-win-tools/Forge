use crate::{
    history::{History, MAX_RECORDS, MAX_RUNS},
    timing::{Builder, Run, Source, duration},
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};

type Object = Map<String, Value>;

pub fn delimiter(text: &str) -> Option<u8> {
    let header = text.lines().next()?;
    if header.len() > 8192 {
        return None;
    }
    b",\t".iter().copied().find(|&separator| {
        let columns: Vec<_> = header
            .split(separator as char)
            .map(|field| field.trim().trim_matches('"').to_lowercase())
            .collect();
        columns
            .iter()
            .any(|s| matches!(s.as_str(), "step" | "name" | "task"))
            && columns
                .iter()
                .any(|s| s == "duration" || s.starts_with("duration_"))
    })
}

pub fn csv(text: &str, delimiter: u8, fallback: &str) -> Result<Vec<Run>> {
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .trim(csv::Trim::All)
        .from_reader(text.as_bytes());
    let headers: Vec<_> = reader.headers()?.iter().map(str::to_lowercase).collect();
    ensure!(
        headers.iter().collect::<HashSet<_>>().len() == headers.len(),
        "Duplicate CSV headers"
    );
    let mut records = Records::new(Source::Csv, fallback);
    for (index, record) in reader.records().enumerate() {
        let row: Object = headers
            .iter()
            .cloned()
            .zip(record?.iter().map(|v| Value::String(v.into())))
            .collect();
        records
            .add(&row)
            .with_context(|| format!("CSV record {}", index + 2))?;
    }
    records.finish()
}

pub fn json(text: &str, fallback: &str) -> Result<Vec<Run>> {
    let root: Value = serde_json::from_str(text).context("Invalid timing JSON")?;
    if root.get("forge_schema").is_some() {
        let history: History = serde_json::from_value(root)?;
        history.validate()?;
        ensure!(!history.runs.is_empty(), "No runs in the exported history");
        return Ok(history.runs);
    }
    if let Some(timers) = root.get("timers") {
        let id = root
            .pointer("/metadata/id")
            .and_then(Value::as_str)
            .unwrap_or(fallback);
        return Ok(vec![npm(
            timers
                .as_object()
                .context("Expected an npm timers object")?,
            id,
            false,
        )?]);
    }
    if let Some(obj) = root.as_object()
        && obj.contains_key("npm")
        && !obj.contains_key("steps")
    {
        return Ok(vec![npm(obj, fallback, true)?]);
    }
    let runs = root.get("runs").unwrap_or(&root);
    let items = runs
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(runs));
    let mut records = Records::new(Source::Json, fallback);
    for (index, item) in items.iter().enumerate() {
        records
            .add(
                item.as_object()
                    .context("Expected a JSON run or step object")?,
            )
            .with_context(|| format!("JSON item {}", index + 1))?;
    }
    records.finish()
}

fn npm(obj: &Object, id: &str, legacy: bool) -> Result<Run> {
    let mut run = Builder::new(Source::Npm, id);
    for (name, value) in obj {
        if legacy && !value.is_number() {
            continue;
        }
        let ms = value
            .as_f64()
            .with_context(|| format!("Expected milliseconds for npm timer {name}"))?;
        if name == "npm" {
            run.total(ms)?;
        } else {
            run.step(name, ms, None, 1)?;
        }
    }
    run.finish()
}

fn scalar(value: &Value, key: &str) -> Result<Option<String>> {
    match value {
        Value::String(s) if s.trim().is_empty() => Ok(None),
        Value::String(s) => Ok(Some(s.trim().into())),
        Value::Number(n) => Ok(Some(n.to_string())),
        Value::Null => Ok(None),
        _ => bail!("Expected a number or text in {key}"),
    }
}

fn field(obj: &Object, keys: &[&str]) -> Result<Option<String>> {
    for key in keys {
        if let Some(value) = obj.get(*key)
            && let Some(value) = scalar(value, key)?
        {
            return Ok(Some(value));
        }
    }
    Ok(None)
}

fn measure(row: &Object, key: &str, unit: &str) -> Result<Option<f64>> {
    let mut ms = None;
    for suffix in ["", "_ms", "_s"] {
        let name = format!("{key}{suffix}");
        if let Some(value) = row.get(&name)
            && let Some(value) = scalar(value, &name)?
        {
            ensure!(ms.is_none(), "Give only one {key} column per record");
            let unit = suffix.strip_prefix('_').unwrap_or(unit);
            ms = Some(duration(&value, unit).with_context(|| format!("Invalid {name}"))?);
        }
    }
    Ok(ms)
}

struct Records<'a> {
    source: Source,
    fallback: &'a str,
    indices: HashMap<String, usize>,
    builders: Vec<Builder>,
    steps: usize,
}

impl<'a> Records<'a> {
    fn new(source: Source, fallback: &'a str) -> Self {
        Self {
            source,
            fallback,
            indices: HashMap::new(),
            builders: Vec::new(),
            steps: 0,
        }
    }

    fn add(&mut self, row: &Object) -> Result<()> {
        let id = field(row, &["run", "run_id", "id"])?.unwrap_or_else(|| self.fallback.into());
        let commit = field(row, &["commit", "sha"])?.unwrap_or_default();
        let unit = field(row, &["unit", "units"])?.unwrap_or_else(|| "ms".into());
        // Nested JSON run objects remain distinct even if their suggested IDs collide.
        let idx = if self.source == Source::Json && row.contains_key("steps") {
            self.builders.len()
        } else {
            *self
                .indices
                .entry(id.clone())
                .or_insert(self.builders.len())
        };
        if idx == self.builders.len() {
            self.builders.push(Builder::new(self.source, &id));
        }
        ensure!(self.builders.len() <= MAX_RUNS, "Too many runs in one file");
        let builder = &mut self.builders[idx];
        builder.commit(&commit)?;
        if let Some(total) = measure(row, "total", &unit)? {
            builder.total(total)?;
        }
        if let Some(items) = row.get("steps") {
            let items = items.as_array().context("steps must be an array")?;
            self.steps += items.len();
            ensure!(self.steps <= MAX_RECORDS, "Too many timing records");
            for (index, item) in items.iter().enumerate() {
                step(
                    builder,
                    item.as_object().context("Expected a step object")?,
                    &unit,
                )
                .with_context(|| format!("Step {}", index + 1))?;
            }
        } else {
            self.steps += 1;
            ensure!(self.steps <= MAX_RECORDS, "Too many timing records");
            step(builder, row, &unit)?;
        }
        Ok(())
    }

    fn finish(self) -> Result<Vec<Run>> {
        ensure!(!self.builders.is_empty(), "No timing rows found");
        self.builders.into_iter().map(Builder::finish).collect()
    }
}

fn step(builder: &mut Builder, row: &Object, default_unit: &str) -> Result<()> {
    let name = field(row, &["step", "name", "task"])?.context("Missing step name")?;
    let unit = field(row, &["unit", "units"])?.unwrap_or_else(|| default_unit.into());
    let ms = measure(row, "duration", &unit)?.context("Missing duration or duration_ms")?;
    let start = measure(row, "start", &unit)?;
    let calls = field(row, &["calls"])?
        .map(|s| s.parse())
        .transpose()?
        .unwrap_or(1);
    builder.step(&name, ms, start, calls)
}

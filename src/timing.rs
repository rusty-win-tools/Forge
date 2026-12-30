use anyhow::{Context, Result, bail, ensure};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

pub const MAX_STEPS: usize = 20_000;
pub const MAX_LABEL: usize = 160;
const MAX_MS: f64 = 366. * 86_400_000.;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Source {
    Cargo,
    MsBuild,
    Npm,
    Csv,
    Json,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Self::Cargo => "Cargo",
            Self::MsBuild => "MSBuild",
            Self::Npm => "Node / npm",
            Self::Csv => "CSV",
            Self::Json => "JSON",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Basis {
    Reported,
    LastEnd,
    Sum,
    Missing,
}

impl Basis {
    pub fn label(self) -> &'static str {
        match self {
            Self::Reported => "reported",
            Self::LastEnd => "last step end",
            Self::Sum => "step sum",
            Self::Missing => "no overall time",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Units {
    #[default]
    Auto,
    Milliseconds,
    Seconds,
    Minutes,
}

impl Units {
    pub const ALL: [Self; 4] = [Self::Auto, Self::Milliseconds, Self::Seconds, Self::Minutes];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Milliseconds => "ms",
            Self::Seconds => "s",
            Self::Minutes => "min",
        }
    }

    pub fn time(self, ms: f64) -> String {
        let (amount, unit) = match self {
            Self::Auto if ms != 0. && ms.abs() < 0.001 => (ms * 1e6, "ns"),
            Self::Auto if ms != 0. && ms.abs() < 1. => (ms * 1e3, "µs"),
            Self::Auto if ms.abs() >= 60_000. => (ms / 60_000., "min"),
            Self::Auto if ms.abs() >= 1_000. => (ms / 1_000., "s"),
            Self::Auto | Self::Milliseconds => (ms, "ms"),
            Self::Seconds => (ms / 1_000., "s"),
            Self::Minutes => (ms / 60_000., "min"),
        };
        if amount != 0. && amount.abs() < 0.001 {
            return format!("{amount:.2e} {unit}");
        }
        let rounded = format!("{amount:.3}");
        format!(
            "{} {unit}",
            rounded.trim_end_matches('0').trim_end_matches('.')
        )
    }

    pub fn optional(self, ms: Option<f64>) -> String {
        ms.map_or_else(|| "—".into(), |v| self.time(v))
    }

    pub fn delta(self, diff: f64) -> String {
        if diff > 0. {
            format!("+{}", self.time(diff))
        } else {
            self.time(diff)
        }
    }
}

pub fn checked(ms: f64) -> Result<f64> {
    ensure!(
        (0.0..=MAX_MS).contains(&ms),
        "Duration must be finite, nonnegative and no longer than 366 days"
    );
    Ok(ms)
}

pub fn duration(value: &str, default_unit: &str) -> Result<f64> {
    ensure!(
        value.len() <= 128 && default_unit.len() <= 32,
        "Duration field is too long"
    );
    let normalized = value.trim().to_lowercase().replace(',', ".");
    if normalized.contains(':') {
        let parts: Vec<_> = normalized.split(':').collect();
        ensure!(parts.len() == 3, "Expected h:mm:ss.sss, got {value:?}");
        let (days, hours) = parts[0].split_once('.').unwrap_or(("0", parts[0]));
        let days = days.parse::<u32>()?;
        let hours = hours.parse::<u32>()?;
        let minutes = parts[1].parse::<u32>()?;
        let seconds = parts[2].parse::<f64>()?;
        ensure!(
            minutes < 60 && (0.0..60.).contains(&seconds),
            "Invalid time {value:?}"
        );
        return checked(
            ((days as f64 * 24. + hours as f64) * 3600. + minutes as f64 * 60. + seconds) * 1000.,
        );
    }

    static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^((?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)(?:e[+-]?[0-9]+)?)\s*([a-zµμ]*)").unwrap()
    });
    let mut text = normalized.as_str();
    ensure!(!text.is_empty(), "Missing duration");
    let mut total = 0.;
    let mut first = true;
    while !text.is_empty() {
        let parsed = NUMBER
            .captures(text)
            .with_context(|| format!("Invalid duration {value:?}"))?;
        text = text[parsed[0].len()..].trim_start();
        let unit = if parsed[2].is_empty() {
            ensure!(
                first && text.is_empty(),
                "Specify units for each part of {value:?}"
            );
            default_unit.trim().to_lowercase()
        } else {
            parsed[2].to_owned()
        };
        let factor = match unit.as_str() {
            "ns" | "nanoseconds" => 1e-6,
            "us" | "µs" | "μs" | "microseconds" => 1e-3,
            "ms" | "millisecond" | "milliseconds" => 1.,
            "s" | "sec" | "secs" | "second" | "seconds" => 1000.,
            "m" | "min" | "mins" | "minute" | "minutes" => 60_000.,
            "h" | "hr" | "hrs" | "hour" | "hours" => 3_600_000.,
            _ => bail!("Unknown time unit {unit:?}; use ns, us, ms, s, min or h"),
        };
        total += parsed[1].parse::<f64>()? * factor;
        first = false;
    }
    checked(total)
}

pub fn validate_label(value: &str, field: &str, max: usize) -> Result<()> {
    ensure!(!value.trim().is_empty(), "{field} is required");
    ensure!(
        value.len() <= max && !value.chars().any(char::is_control),
        "{field} must be a single line of at most {max} UTF-8 bytes"
    );
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Step {
    pub name: String,
    pub duration_ms: f64,
    pub start_ms: Option<f64>,
    pub calls: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Run {
    pub id: String,
    pub commit: String,
    pub source: Source,
    pub total_ms: Option<f64>,
    pub basis: Basis,
    pub steps: Vec<Step>,
}

impl Run {
    pub fn validate(&self) -> Result<()> {
        validate_label(&self.id, "Run ID", MAX_LABEL)?;
        if !self.commit.is_empty() {
            validate_label(&self.commit, "Commit", MAX_LABEL)?;
        }
        ensure!(
            self.steps.len() <= MAX_STEPS,
            "Too many steps in {}",
            self.id
        );
        ensure!(
            !self.steps.is_empty() || self.total_ms.is_some(),
            "No timing records in {}",
            self.id
        );
        ensure!(
            self.total_ms.is_none() == (self.basis == Basis::Missing),
            "Inconsistent total for {}",
            self.id
        );
        if let Some(total) = self.total_ms {
            checked(total)?;
        }
        let mut names = HashSet::new();
        for step in &self.steps {
            validate_label(&step.name, "Step name", 512)?;
            ensure!(
                names.insert(&step.name) && step.calls > 0,
                "Invalid or duplicate step {}",
                step.name
            );
            checked(step.duration_ms)?;
            if let Some(start) = step.start_ms {
                checked(start)?;
            }
        }
        Ok(())
    }

    pub fn metric(&self, name: Option<&str>) -> Option<f64> {
        match name {
            None => self.total_ms,
            Some(name) => self
                .steps
                .iter()
                .find(|s| s.name == name)
                .map(|s| s.duration_ms),
        }
    }
}

pub struct Builder {
    run: Run,
    index: HashMap<String, usize>,
    last_end: f64,
    all_timed: bool,
    rows: usize,
}

impl Builder {
    pub fn new(source: Source, id: &str) -> Self {
        Self {
            run: Run {
                id: id.trim().into(),
                source,
                commit: String::new(),
                total_ms: None,
                basis: Basis::Missing,
                steps: Vec::new(),
            },
            index: HashMap::new(),
            last_end: 0.,
            all_timed: true,
            rows: 0,
        }
    }

    pub fn commit(&mut self, commit: &str) -> Result<()> {
        if !commit.trim().is_empty() {
            ensure!(
                self.run.commit.is_empty() || self.run.commit == commit.trim(),
                "Conflicting commits for run {}",
                self.run.id
            );
            self.run.commit = commit.trim().into();
        }
        Ok(())
    }

    pub fn total(&mut self, ms: f64) -> Result<()> {
        ensure!(
            self.run.total_ms.is_none_or(|old| (ms - old).abs() < 1e-6),
            "Conflicting totals for {}. Split multiple builds into separate inputs or use distinct run IDs.",
            self.run.id
        );
        self.run.total_ms = Some(checked(ms)?);
        self.run.basis = Basis::Reported;
        Ok(())
    }

    pub fn step(&mut self, name: &str, ms: f64, start: Option<f64>, calls: u32) -> Result<()> {
        self.rows += 1;
        ensure!(
            self.rows <= MAX_STEPS,
            "More than {MAX_STEPS} step records in a run"
        );
        let name = name.trim();
        validate_label(name, "Step name", 512)?;
        ensure!(calls > 0, "Step {name} has zero calls");
        checked(ms)?;
        if let Some(value) = start {
            self.last_end = self.last_end.max(checked(checked(value)? + ms)?);
        } else {
            self.all_timed = false;
        }
        if let Some(index) = self.index.get(name) {
            let s = &mut self.run.steps[*index];
            s.duration_ms = checked(s.duration_ms + ms)?;
            s.start_ms = s.start_ms.zip(start).map(|(a, b)| a.min(b));
            s.calls = s.calls.checked_add(calls).context("Too many step calls")?;
        } else {
            self.index.insert(name.into(), self.run.steps.len());
            self.run.steps.push(Step {
                name: name.into(),
                duration_ms: ms,
                start_ms: start,
                calls,
            });
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<Run> {
        let r = &mut self.run;
        // Parallel Cargo work and nested npm/MSBuild timers must not be summed as wall time.
        if r.total_ms.is_none() && !r.steps.is_empty() {
            if self.all_timed {
                r.total_ms = Some(self.last_end);
                r.basis = Basis::LastEnd;
            } else if matches!(r.source, Source::Json | Source::Csv) {
                r.total_ms = Some(checked(r.steps.iter().map(|s| s.duration_ms).sum())?);
                r.basis = Basis::Sum;
            }
        }
        r.validate()?;
        Ok(self.run)
    }
}

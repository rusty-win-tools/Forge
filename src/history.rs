use crate::{
    compare::Gates,
    timing::{MAX_LABEL, Run, Units, validate_label},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::{File, OpenOptions},
    io::{ErrorKind, Read, Write},
    path::Path,
};

pub const MAX_RUNS: usize = 500;
pub const MAX_RECORDS: usize = 100_000;
pub const MAX_BYTES: usize = 32 * 1024 * 1024;
pub const HISTORY_FILE: &str = "history.json";
pub const SETTINGS_FILE: &str = "preferences.json";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct History {
    pub forge_schema: u32,
    pub runs: Vec<Run>,
}

impl Default for History {
    fn default() -> Self {
        Self {
            forge_schema: 1,
            runs: Vec::new(),
        }
    }
}

#[derive(Clone)]
pub struct Labels {
    pub id: String,
    pub commit: String,
}

impl From<&Run> for Labels {
    fn from(run: &Run) -> Self {
        Self {
            id: run.id.clone(),
            commit: run.commit.clone(),
        }
    }
}

impl History {
    pub fn load(path: &Path) -> Result<Self> {
        let file = match File::open(path) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e.into()),
        };
        let mut bytes = Vec::new();
        file.take((MAX_BYTES + 1) as u64).read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= MAX_BYTES, "History exceeds 32 MiB");
        let history: Self = serde_json::from_slice(&bytes).context("Invalid history file")?;
        history.validate()?;
        Ok(history)
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(self.forge_schema == 1, "Unsupported Forge history version");
        ensure!(
            self.runs.len() <= MAX_RUNS,
            "History is limited to {MAX_RUNS} runs"
        );
        ensure!(
            self.runs.iter().map(|r| r.steps.len()).sum::<usize>() <= MAX_RECORDS,
            "History is limited to {MAX_RECORDS} steps. Export and remove older runs first."
        );
        let mut ids = HashSet::new();
        for run in &self.runs {
            ensure!(ids.insert(run.id.trim()), "Duplicate run ID: {}", run.id);
            run.validate()?;
        }
        Ok(())
    }

    pub fn check_labels(&self, labels: &[Labels]) -> Result<()> {
        ensure!(!labels.is_empty(), "No runs to add");
        ensure!(
            labels.len() + self.runs.len() <= MAX_RUNS,
            "History is limited to {MAX_RUNS} runs. Export and remove older runs first."
        );
        let mut used: HashSet<&str> = self.runs.iter().map(|r| r.id.trim()).collect();
        for (i, label) in labels.iter().enumerate() {
            validate_label(label.id.trim(), "Run ID", MAX_LABEL)
                .with_context(|| format!("Run {}", i + 1))?;
            ensure!(
                used.insert(label.id.trim()),
                "Run {}: {:?} already exists. Choose a unique ID.",
                i + 1,
                label.id.trim()
            );
            if !label.commit.trim().is_empty() {
                validate_label(label.commit.trim(), "Commit", MAX_LABEL)
                    .with_context(|| format!("Run {}", i + 1))?;
            }
        }
        Ok(())
    }

    pub fn appended(&self, batch: &[Run], labels: &[Labels]) -> Result<Self> {
        ensure!(batch.len() == labels.len(), "Missing run labels");
        self.check_labels(labels)?;
        let mut history = self.clone();
        for (run, labels) in batch.iter().zip(labels) {
            let mut added = run.clone();
            added.id = labels.id.trim().into();
            added.commit = labels.commit.trim().into();
            history.runs.push(added);
        }
        history.validate()?;
        Ok(history)
    }

    pub fn without(&self, id: &str) -> Result<Self> {
        let mut history = self.clone();
        history.runs.retain(|run| run.id != id);
        ensure!(self.runs.len() > history.runs.len(), "Run not found");
        Ok(history)
    }

    fn bytes(&self) -> Result<Vec<u8>> {
        self.validate()?;
        let data = serde_json::to_vec(self)?;
        ensure!(
            data.len() <= MAX_BYTES,
            "History exceeds 32 MiB. Export and remove older runs first."
        );
        Ok(data)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        pulse_ui::save(path, self.bytes()?).context("Could not save history")
    }

    pub fn export(&self, path: &Path) -> Result<()> {
        let bytes = self.bytes()?;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .context("Choose a new JSON file name. Existing files are not overwritten.")?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        Ok(())
    }

    pub fn get(&self, id: &str) -> Option<&Run> {
        self.runs.iter().find(|run| run.id == id)
    }

    pub fn trend(&self, step: Option<&str>, query: &str) -> Vec<(&Run, Option<f64>)> {
        let mut filter = pulse_ui::TextFilter::new(query);
        self.runs
            .iter()
            .filter(|run| {
                filter.matches(&run.id)
                    || filter.matches(&run.commit)
                    || filter.matches(run.source.label())
            })
            .map(|run| (run, run.metric(step)))
            .collect()
    }
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub units: Units,
    pub gates: Gates,
    pub baseline: String,
    pub current: String,
}

impl Preferences {
    pub fn load(path: &Path) -> Self {
        let read = || -> Option<Self> {
            let mut bytes = Vec::new();
            File::open(path)
                .ok()?
                .take(8192)
                .read_to_end(&mut bytes)
                .ok()?;
            let prefs: Self = serde_json::from_slice(&bytes).ok()?;
            ((0.0..=10_000.).contains(&prefs.gates.percent)
                && (0.0..=86_400_000.).contains(&prefs.gates.min_ms))
            .then_some(prefs)
        };
        read().unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        pulse_ui::save(path, serde_json::to_vec(self)?)?;
        Ok(())
    }

    pub fn reconcile(&mut self, history: &History) {
        if history.get(&self.current).is_none() {
            self.current = history
                .runs
                .last()
                .map(|r| r.id.clone())
                .unwrap_or_default();
        }
        if history.get(&self.baseline).is_none() || self.baseline == self.current {
            self.baseline = history
                .runs
                .iter()
                .rev()
                .find(|r| r.id != self.current)
                .map(|r| r.id.clone())
                .unwrap_or_default();
        }
    }

    pub fn select(&mut self, id: &str, baseline: bool) {
        let (chosen, other) = if baseline {
            (&mut self.baseline, &mut self.current)
        } else {
            (&mut self.current, &mut self.baseline)
        };
        if other == id {
            std::mem::swap(chosen, other);
        } else {
            *chosen = id.to_owned();
        }
    }
}

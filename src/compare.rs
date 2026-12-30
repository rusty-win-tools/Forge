use crate::timing::Run;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Gates {
    pub percent: f64,
    pub min_ms: f64,
}

impl Default for Gates {
    fn default() -> Self {
        Self {
            percent: 10.,
            min_ms: 100.,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Regression,
    Slower,
    Faster,
    Same,
    Added,
    Removed,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Self::Regression => "Regression",
            Self::Slower => "Below gate",
            Self::Faster => "Faster",
            Self::Same => "Same",
            Self::Added => "Added",
            Self::Removed => "Missing",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Change {
    pub name: String,
    pub before: Option<f64>,
    pub after: Option<f64>,
    pub start: Option<f64>,
    pub status: Status,
}

impl Change {
    fn new(
        name: &str,
        before: Option<f64>,
        after: Option<f64>,
        start: Option<f64>,
        gates: Gates,
    ) -> Self {
        let status = match (before, after) {
            (Some(a), Some(b)) => {
                let delta = difference(a, b);
                if delta == 0. {
                    Status::Same
                } else if delta < 0. {
                    Status::Faster
                } else if delta >= gates.min_ms && delta * 100. >= gates.percent * a {
                    Status::Regression
                } else {
                    Status::Slower
                }
            }
            (None, Some(_)) => Status::Added,
            _ => Status::Removed,
        };
        Self {
            name: name.into(),
            before,
            after,
            start,
            status,
        }
    }

    pub fn delta(&self) -> Option<f64> {
        self.before.zip(self.after).map(|(a, b)| difference(a, b))
    }

    pub fn percent(&self) -> String {
        self.before
            .zip(self.after)
            .map_or_else(|| "—".into(), |(a, b)| percent(a, b))
    }
}

pub fn difference(before: f64, after: f64) -> f64 {
    let delta = after - before;
    if delta.abs() < 1e-9 { 0. } else { delta }
}

pub fn percent(before: f64, after: f64) -> String {
    let delta = difference(before, after);
    if delta == 0. {
        return "0%".into();
    }
    if before == 0. {
        return "from 0".into();
    }
    let pct = delta / before * 100.;
    if pct > 1_000_000. {
        return ">1M%".into();
    }
    if pct.abs() < 0.05 {
        return if pct < 0. { "−<0.1%" } else { "+<0.1%" }.into();
    }
    format!("{pct:+.1}%")
}

#[derive(Default)]
pub struct Comparison {
    pub rows: Vec<Change>,
    pub earliest: Option<Change>,
    pub chronological: bool,
    pub regressions: usize,
}

impl Comparison {
    pub fn between(baseline: &Run, current: &Run, gates: Gates) -> Self {
        let mut previous: HashMap<_, _> = baseline
            .steps
            .iter()
            .map(|s| (s.name.as_str(), s.duration_ms))
            .collect();
        let mut rows = Vec::new();
        for step in &current.steps {
            rows.push(Change::new(
                &step.name,
                previous.remove(step.name.as_str()),
                Some(step.duration_ms),
                step.start_ms,
                gates,
            ));
        }
        for step in &baseline.steps {
            if previous.contains_key(step.name.as_str()) {
                rows.push(Change::new(
                    &step.name,
                    Some(step.duration_ms),
                    None,
                    None,
                    gates,
                ));
            }
        }
        let slow: Vec<_> = rows
            .iter()
            .filter(|row| row.status == Status::Regression)
            .collect();
        let regressions = slow.len();
        let chronological = slow.iter().all(|s| s.start.is_some());
        let earliest = if chronological {
            slow.into_iter()
                .min_by(|a, b| a.start.unwrap().total_cmp(&b.start.unwrap()))
        } else {
            slow.first().copied()
        }
        .cloned();
        Self {
            rows,
            earliest,
            chronological,
            regressions,
        }
    }

    pub fn by_impact(&self) -> Vec<usize> {
        let mut order: Vec<_> = (0..self.rows.len()).collect();
        order.sort_by(|&a, &b| {
            let key = |index: usize| {
                let row = &self.rows[index];
                (
                    row.status == Status::Regression,
                    row.delta().unwrap_or_default(),
                )
            };
            key(b)
                .partial_cmp(&key(a))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        order
    }
}

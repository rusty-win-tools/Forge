#[path = "local.rs"]
mod local;

use anyhow::{Context, Result, bail, ensure};
use rusty_forge_engine::{
    compare::{Comparison, Gates, Status, difference, percent},
    history::{HISTORY_FILE, History, Labels, MAX_RECORDS, Preferences, SETTINGS_FILE},
    import::{self, Batch},
    timing::{Run, Units},
};
use serde_json::{Value, json};
use std::{fs::File, path::PathBuf};

const PAGE: usize = 64;

#[derive(Default)]
pub struct Engine {
    project: Option<Project>,
    incoming: Option<Batch>,
    revision: u64,
}

struct Project {
    dir: PathBuf,
    history: History,
    prefs: Preferences,
}

#[derive(serde::Deserialize)]
struct RunLabel {
    id: String,
    commit: String,
}

impl Project {
    fn load(dir: PathBuf) -> Result<Self> {
        let history = History::load(&dir.join(HISTORY_FILE))
            .context("Preview history could not be read. No records were overwritten.")?;
        let mut prefs = Preferences::load(&dir.join(SETTINGS_FILE));
        prefs.reconcile(&history);
        Ok(Self {
            dir,
            history,
            prefs,
        })
    }

    fn save_preferences(&mut self, prefs: Preferences) -> Result<()> {
        prefs.save(&self.dir.join(SETTINGS_FILE))?;
        self.prefs = prefs;
        Ok(())
    }

    fn replace(&mut self, next: History, imported: bool) -> Result<Value> {
        let path = self.dir.join(HISTORY_FILE);
        let lock = File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.dir.join("history.lock"))?;
        lock.try_lock()
            .context("History is being saved in another window. Try again.")?;
        let latest = History::load(&path)?;
        ensure!(
            serde_json::to_vec(&latest)? == serde_json::to_vec(&self.history)?,
            "History changed in another window. Reload before saving."
        );
        next.save(&path)?;
        self.history = next;
        if imported {
            self.prefs.current.clear();
        }
        self.prefs.reconcile(&self.history);
        // A settings failure must not turn a committed batch into a retryable import.
        let mut state = self.state();
        if let Err(error) = self.prefs.save(&self.dir.join(SETTINGS_FILE)) {
            state["warning"] = json!(format!(
                "History saved, but selections were not saved: {error}"
            ));
        }
        Ok(state)
    }

    fn summary(&self, run: &Run) -> Value {
        json!({
            "id":run.id, "commit":run.commit, "source":run.source.label(), "steps":run.steps.len(),
            "total":self.prefs.units.optional(run.total_ms), "basis":run.basis.label()
        })
    }

    fn state(&self) -> Value {
        json!({
            "runs":self.history.runs.iter().map(|run|self.summary(run)).collect::<Vec<_>>(),
            "current":self.prefs.current, "baseline":self.prefs.baseline,
            "units":Units::ALL.map(Units::label), "unit":self.prefs.units.label(),
            "percent":self.prefs.gates.percent, "minMs":self.prefs.gates.min_ms
        })
    }

    fn totals(&self, step: Option<&str>) -> Value {
        let u = self.prefs.units;
        let metric = |id: &str| self.history.get(id).and_then(|run| run.metric(step));
        let before = metric(&self.prefs.baseline);
        let now = metric(&self.prefs.current);
        let delta = before
            .zip(now)
            .map(|(a, b)| format!("{}  ·  {}", u.delta(difference(a, b)), percent(a, b)));
        json!({"before":u.optional(before),"now":u.optional(now),"delta":delta.unwrap_or_else(|| "—".into())})
    }

    fn trend(&self, r: &Value) -> Value {
        let step = r["step"].as_str();
        let unit = self.prefs.units;
        let points = self
            .history
            .trend(step, r["query"].as_str().unwrap_or_default().trim());
        let peak = points.iter().filter_map(|(_, ms)| *ms).fold(0.0, f64::max);
        let axis = [peak, peak / 2., 0.].map(|ms| unit.time(ms));
        let series: Vec<_> = points
            .into_iter()
            .map(|(run, value)| json!({"id":run.id,"ms":value,"label":unit.optional(value)}))
            .collect();
        json!({"totals": self.totals(step),"series":series,"axis":axis})
    }

    fn compare(&self, r: &Value) -> Result<Value> {
        let baseline = self
            .history
            .get(&self.prefs.baseline)
            .context("Import at least two runs to compare.")?;
        let current = self
            .history
            .get(&self.prefs.current)
            .context("Select a current run.")?;
        let comparison = Comparison::between(baseline, current, self.prefs.gates);
        let mut order = if r["impact"] == false {
            (0..comparison.rows.len()).collect()
        } else {
            comparison.by_impact()
        };
        let search = search_term(r);
        order.retain(|&i| {
            let change = &comparison.rows[i];
            (r["regressions"] != true || change.status == Status::Regression)
                && change.name.to_lowercase().contains(&search)
        });
        let u = self.prefs.units;
        let rows: Vec<_> = order.iter().skip(offset(r)?).take(PAGE).map(|&i| {
            let change = &comparison.rows[i];
            json!({
                "name":change.name, "before":u.optional(change.before), "now":u.optional(change.after),
                "delta":change.delta().map_or_else(|| "—".into(),|d|u.delta(d)),
                "percent":change.percent(),"status":change.status.label(),"start":u.optional(change.start)
            })
        }).collect();
        let first = comparison.earliest.as_ref().map(|change| {
            let when = if comparison.chronological {
                format!(
                    "Earliest regression: {} at {}",
                    change.name,
                    u.optional(change.start)
                )
            } else {
                format!(
                    "First listed regression: {} · start times incomplete",
                    change.name
                )
            };
            format!(
                "{when}  ·  {} ({})",
                u.delta(change.delta().unwrap_or_default()),
                change.percent()
            )
        });
        Ok(
            json!({"totals":self.totals(None), "regressions":comparison.regressions, "first":first,
            "firstStep": comparison.earliest.as_ref().map(|change| &change.name),
            "mixed":baseline.basis != current.basis || baseline.source != current.source,
            "count":order.len(), "rows":rows}),
        )
    }

    fn steps(&self, run: &Run, r: &Value) -> Result<Value> {
        let search = search_term(r);
        let mut steps: Vec<_> = run
            .steps
            .iter()
            .filter(|step| step.name.to_lowercase().contains(&search))
            .collect();
        if r["longest"] != false {
            steps.sort_by(|a, b| b.duration_ms.total_cmp(&a.duration_ms));
        }
        let peak = steps
            .iter()
            .map(|step| step.duration_ms)
            .fold(0.0, f64::max);
        let u = self.prefs.units;
        let rows: Vec<_> = steps.iter().skip(offset(r)?).take(PAGE).map(|step|json!({
            "name":step.name, "time":u.time(step.duration_ms), "start":u.optional(step.start_ms),
            "calls":step.calls, "ms":step.duration_ms
        })).collect();
        Ok(json!({"run":self.summary(run),"count":steps.len(),"rows":rows,"peak":peak}))
    }
}

fn search_term(r: &Value) -> String {
    r["query"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_lowercase()
}

fn offset(r: &Value) -> Result<usize> {
    Ok(usize::try_from(r["offset"].as_u64().unwrap_or_default())?)
}

fn parse_batch(r: &Value) -> Result<Batch> {
    if let Some(input) = r.get("text") {
        ensure!(
            r.get("paths").is_none(),
            "Choose either files or pasted text."
        );
        let text = input.as_str().context("Paste a timing report.")?;
        ensure!(
            text.len() <= import::MAX_PASTE,
            "Paste up to 1 MiB or choose timing files."
        );
        let runs = import::parse(text, "pasted-run")?;
        return Ok(Batch {
            origins: vec!["Pasted timing text".into(); runs.len()],
            runs,
        });
    }
    let paths: Vec<PathBuf> = serde_json::from_value(r["paths"].clone())?;
    ensure!(
        (1..=16).contains(&paths.len()),
        "Choose 1–16 local timing reports."
    );
    let _guards = paths
        .iter()
        .map(|path| local::guard(path, true))
        .collect::<Result<Vec<_>>>()?;
    import::files(&paths)
}

impl Engine {
    pub fn handle(&mut self, r: &Value) -> Result<Value> {
        let op = r["op"].as_str().context("Choose a Forge command.")?;
        if self.project.is_none() || op == "reload" {
            let folder = if let Some(p) = &self.project {
                p.dir.clone()
            } else {
                crate::data_dir()?
            };
            self.project = Some(Project::load(folder)?);
        }
        let project = self.project.as_mut().context("Open history first.")?;
        match op {
            "state" | "reload" => Ok(project.state()),
            "preview" => {
                ensure!(
                    self.incoming.is_none(),
                    "Save or discard the pending batch first."
                );
                let batch = parse_batch(r)?;
                self.revision += 1;
                let result = json!({"revision":self.revision, "origins":batch.origins,
                    "runs":batch.runs.iter().map(|run|project.summary(run)).collect::<Vec<_>>()});
                self.incoming = Some(batch);
                Ok(result)
            }
            "labels" | "save" | "discard" => {
                ensure!(
                    r["revision"] == self.revision,
                    "This preview changed. Review the latest batch."
                );
                if op == "discard" {
                    self.incoming = None;
                    return Ok(json!(true));
                }
                let batch = self
                    .incoming
                    .as_ref()
                    .context("Preview some timings before saving.")?;
                let inputs: Vec<RunLabel> = serde_json::from_value(r["labels"].clone())?;
                let labels: Vec<_> = inputs
                    .into_iter()
                    .map(|item| Labels {
                        id: item.id,
                        commit: item.commit,
                    })
                    .collect();
                if op == "labels" {
                    ensure!(labels.len() == batch.runs.len(), "Review every run label.");
                    let check = project.history.check_labels(&labels).and_then(|()| {
                        let count: usize = project.history.runs.iter().chain(&batch.runs)
                            .map(|run| run.steps.len()).sum();
                        ensure!(count <= MAX_RECORDS, "History is limited to {MAX_RECORDS} steps. Export and remove older runs first.");
                        Ok(())
                    });
                    return Ok(match check {
                        Ok(()) => json!({"valid":true}),
                        Err(error) => json!({"valid":false,"message":format!("{error:#}")}),
                    });
                }
                let next = project.history.appended(&batch.runs, &labels)?;
                let state = project.replace(next, true)?;
                self.incoming = None;
                Ok(state)
            }
            "remove" => {
                ensure!(
                    r["confirmed"] == true && r["id"] == project.prefs.current,
                    "Confirm removal of the current run."
                );
                let next = project.history.without(&project.prefs.current)?;
                project.replace(next, false)
            }
            "export" => {
                let path = PathBuf::from(r["path"].as_str().context("Choose a new file.")?);
                ensure!(
                    crate::store::local(&path) && path.extension().is_some_and(|ext| ext == "json"),
                    "Choose a new local .json file."
                );
                ensure!(!project.history.runs.is_empty(), "Import a run first.");
                let _guards = local::guard(&path, false)?;
                project.history.export(&path)?;
                Ok(json!(project.history.runs.len()))
            }
            "select" => {
                let mut prefs = project.prefs.clone();
                let id = r["id"].as_str().context("Select a run.")?;
                ensure!(
                    project.history.get(id).is_some(),
                    "Run not found. Reload history."
                );
                prefs.select(id, r["baseline"] == true);
                prefs.reconcile(&project.history);
                project.save_preferences(prefs)?;
                Ok(project.state())
            }
            "resetGates" => {
                let mut prefs = project.prefs.clone();
                prefs.gates = Gates::default();
                project.save_preferences(prefs)?;
                Ok(project.state())
            }
            "settings" => {
                let mut prefs = project.prefs.clone();
                prefs.units = Units::ALL
                    .into_iter()
                    .find(|unit| r["unit"] == unit.label())
                    .context("Choose a display unit.")?;
                let percent = r["percent"]
                    .as_f64()
                    .context("Enter a percent threshold.")?;
                let min_ms = r["minMs"]
                    .as_f64()
                    .context("Enter a millisecond threshold.")?;
                ensure!(
                    (0.0..=10_000.).contains(&percent) && (0.0..=86_400_000.).contains(&min_ms),
                    "Thresholds must be 0–10,000% and 0–86,400,000 ms."
                );
                prefs.gates = Gates { percent, min_ms };
                project.save_preferences(prefs)?;
                Ok(project.state())
            }
            "trend" => Ok(project.trend(r)),
            "compare" => project.compare(r),
            "steps" => {
                let run = if let Some(index) = r["preview"].as_u64() {
                    ensure!(
                        r["revision"] == self.revision,
                        "Review the latest import first."
                    );
                    let batch = self.incoming.as_ref().context("Preview a report first.")?;
                    batch
                        .runs
                        .get(usize::try_from(index)?)
                        .context("Choose a run from the batch.")?
                } else {
                    project
                        .history
                        .get(&project.prefs.current)
                        .context("Select a build in History.")?
                };
                project.steps(run, r)
            }
            _ => bail!("Unknown Forge command."),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        sync::atomic::{AtomicUsize, Ordering},
    };

    struct Fixture(PathBuf);
    impl Fixture {
        fn open() -> (Self, Engine) {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let dir = PathBuf::from("src").join(format!(
                "forge-preview-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&dir).unwrap();
            let project = Project::load(dir.clone()).unwrap();
            (
                Self(dir),
                Engine {
                    project: Some(project),
                    ..Engine::default()
                },
            )
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn labels_are_atomic_and_comparison_uses_saved_gate_and_step_metric() {
        let (fixture, mut e) = Fixture::open();
        let batch = e
            .handle(&json!({"op":"preview","text":"run,step,duration_ms\na,link,100\nb,link,250"}))
            .unwrap();
        let mut save = json!({"op":"save","revision":batch["revision"],"labels":[{"id":"one","commit":"A"},{"id":"one","commit":"B"}]});
        let mut check = save.clone();
        check["op"] = json!("labels");
        assert_eq!(e.handle(&check).unwrap()["valid"], false);
        check["labels"][1]["id"] = json!("two");
        assert_eq!(e.handle(&check).unwrap()["valid"], true);
        assert!(e.handle(&save).is_err());
        assert!(!fixture.0.join(HISTORY_FILE).exists());
        save["labels"][1]["id"] = json!("two");
        e.handle(&save).unwrap();
        let result = e.handle(&json!({"op":"compare"})).unwrap();
        assert_eq!(result["regressions"], 1);
        assert_eq!(result["firstStep"], "link");
        assert_eq!(result["mixed"], false);
        e.handle(&json!({"op":"settings","unit":"s","percent":10,"minMs":200}))
            .unwrap();
        e.handle(&json!({"op":"reload"})).unwrap();
        assert_eq!(
            e.handle(&json!({"op":"compare"})).unwrap()["regressions"],
            0
        );
        let trend = e
            .handle(&json!({"op":"trend","step":"link","query":"B"}))
            .unwrap();
        assert_eq!(trend["series"][0]["label"], "0.25 s");
        assert_eq!(trend["axis"], json!(["0.25 s", "0.125 s", "0 s"]));
        e.handle(&json!({"op":"resetGates"})).unwrap();
        assert_eq!(
            e.handle(&json!({"op":"compare"})).unwrap()["regressions"],
            1
        );
    }

    #[test]
    fn step_scale_uses_all_filtered_measurements_not_just_the_page() {
        let (_fixture, mut e) = Fixture::open();
        let mut input = "step,duration_ms\nother,1000\n".to_owned();
        for i in 0..=PAGE {
            input.push_str(&format!("job-{i},{}\n", i + 1));
        }
        let batch = e.handle(&json!({"op":"preview","text":input})).unwrap();
        let page = e
            .handle(&json!({
                "op":"steps","preview":0,"revision":batch["revision"],"longest":true,
                "query":"job","offset":PAGE
            }))
            .unwrap();
        assert_eq!(page["count"], PAGE + 1);
        assert_eq!(page["peak"].as_f64(), Some((PAGE + 1) as f64));
        assert_eq!(page["rows"][0]["ms"].as_f64(), Some(1.));
    }

    #[test]
    fn reviewed_lists_stage_atomically_and_never_replace_pending_reports() {
        let (fixture, mut e) = Fixture::open();
        let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(&fixture.0);
        let csv = folder.join("a.csv");
        let log = folder.join("b.log");
        fs::write(&csv, "run,step,duration_ms\na,link,125\n").unwrap();
        fs::write(&log, [1, 0, 2]).unwrap();
        for paths in [
            json!([]),
            json!([csv, log]),
            json!([csv, folder]),
            json!(vec![&csv; 17]),
            json!([csv, r"\\host\share\log.txt"]),
        ] {
            assert!(e.handle(&json!({"op":"preview","paths":paths})).is_err());
            assert!(e.incoming.is_none());
        }
        fs::write(&log, "Build succeeded in 2s").unwrap();
        let page = e
            .handle(&json!({"op":"preview","paths":[csv,log]}))
            .unwrap();
        assert_eq!(page["runs"].as_array().unwrap().len(), 2);
        assert!(e.handle(&json!({"op":"preview","paths":[log]})).is_err());
        assert_eq!(
            e.handle(&json!({"op":"steps","revision":page["revision"],"preview":0}))
                .unwrap()["rows"][0]["name"],
            "link"
        );
        assert!(!folder.join(HISTORY_FILE).exists());
    }

    #[test]
    fn invalid_external_history_blocks_writes_and_preserves_the_preview() {
        let (fixture, mut e) = Fixture::open();
        let batch = e
            .handle(&json!({"op":"preview","text":"Build succeeded in 2s"}))
            .unwrap();
        let file = fixture.0.join(HISTORY_FILE);
        fs::write(&file, b"invalid").unwrap();
        assert!(
            e.handle(
                &json!({"op":"save","revision":batch["revision"],"labels":[{"id":"r","commit":""}]})
            )
            .is_err()
        );
        assert_eq!(fs::read(file).unwrap(), b"invalid");
        assert!(e.incoming.is_some());
    }
}

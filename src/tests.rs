use crate::{
    compare::{Comparison, Gates, Status, difference, percent},
    history::{History, Labels, Preferences},
    import::{files, parse},
    timing::{Basis, Source, Units, duration},
};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = PathBuf::from("target").join(format!(
            "forge-fixture-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all("target").unwrap();
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn write(&self, name: &str, bytes: impl AsRef<[u8]>) -> PathBuf {
        let file = self.0.join(name);
        fs::write(&file, bytes).unwrap();
        file
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

const CARGO: &str = r#"<!DOCTYPE html><html><body>
<table><tr><td>Total time:</td><td>1m 3.4s (63.4s)</td></tr></table>
<script>
const UNIT_DATA = [
  {"i":3,"name":"editor","version":"1.1.0","mode":"todo","target":" editor \"bin\" (test)",
   "features":[],"start":12.24,"duration":50.3,"unblocked_units":[],
   "sections":[["frontend",{"start":0,"end":24}]]},
  {"i":0,"name":"canvas","version":"0.2.1","mode":"todo","target":"","start":0.04,"duration":33.48}
];
const CONCURRENCY_DATA = [{"t":1.24,"active":2}];
</script></body></html>"#;

const MSBUILD: &str = r#"MSBuild version 17.12.0 for .NET
Project Evaluation Performance Summary:
       17 ms  C:\workspace\Editor\Editor.csproj  1 calls
Project Performance Summary:
     1240 ms  C:\workspace\Editor\Editor.csproj  1 calls
Target Performance Summary:
       16 ms  ResolveReferences                         1 calls
      841 ms  CoreCompile                               1 calls
Task Performance Summary:
        6 ms  Copy                                      4 calls
      827 ms  Csc                                       1 calls
Build succeeded.
    0 Warning(s)
    0 Error(s)
Time Elapsed 00:00:01.51"#;

const NPM: &str = r#"{
  "metadata":{"id":"2026-06-11T12_30_37_123Z","command":["run","build"],"version":"10.9.0"},
  "timers":{"npm:load:whichnode":1,"npm:load":12,"command:run":1323,"npm":1384},
  "unfinishedTimers":{"unfinished-command":[200,0]}
}"#;

const CSV: &str = r#"run,commit,step,duration,unit,start,total_ms
r42,104ab3,compile,1.2,s,0.42,1800
r42,104ab3,"resolve, deps",200,ms,0,
r42,104ab3,check,0,ms,45,
r42,104ab3,retired,90,ms,1700,
r43,67d8cf,compile,2050,ms,490,2680
r43,67d8cf,"resolve, deps",350,ms,0,
r43,67d8cf,check,120,ms,120,
r43,67d8cf,link,95,ms,2550,"#;

#[test]
fn cargo_html_uses_reported_wall_time_and_starts_not_overlapping_work_sum() {
    let dir = Fixture::new();
    let reports = files(&[dir.write("cargo-timing.html", CARGO)]).unwrap();
    let run = &reports.runs[0];
    assert_eq!(run.id, "cargo-timing");
    assert_eq!(run.source, Source::Cargo);
    assert_eq!(run.total_ms, Some(63_400.));
    assert_eq!(run.metric(Some("canvas")), Some(33_480.));
    assert_eq!(run.steps[0].name, "editor \"bin\" (test)");
    assert_eq!(run.steps[0].start_ms, Some(12_240.));
    assert!(parse("<script>const UNIT_DATA = getData()</script>", "invalid").is_err());
}

#[test]
fn same_named_reports_need_unique_labels_before_one_batch_can_be_saved() {
    let first = Fixture::new();
    let second = Fixture::new();
    let imported = files(&[
        first.write("cargo-timing.html", CARGO),
        second.write("cargo-timing.html", CARGO.replace("50.3", "49.0")),
    ])
    .unwrap();
    assert_ne!(imported.origins[0], imported.origins[1]);
    let runs = imported.runs;
    let mut labels: Vec<_> = runs.iter().map(Labels::from).collect();
    let history = History::default();
    assert!(history.appended(&runs, &labels).is_err());
    labels[1].id = "next".into();
    let history = history.appended(&runs, &labels).unwrap();
    assert_eq!(history.get("next").unwrap().steps[0].duration_ms, 49_000.);
}

#[test]
fn cargo_json_events_and_plain_finished_lines_do_not_invent_units() {
    let lines = r#"{"reason":"compiler-artifact","target":{"name":"canvas"}}
{"reason":"timing-info","package_id":"registry+example#canvas@1.0.0","target":{"name":"canvas","kind":["lib"]},"start":0.2,"duration":1.35}
{"reason":"build-finished","success":true}"#;
    let run = &parse(lines, "r18").unwrap()[0];
    assert_eq!(run.basis, Basis::LastEnd);
    assert_eq!(run.total_ms, Some(1550.));
    assert_eq!(run.metric(Some("canvas (lib)")), Some(1350.));
    let run = &parse("Compiling canvas v2.2.1\n\x1b[32m    Finished\x1b[0m `dev` profile [unoptimized] target(s) in 2m 04.2s", "build").unwrap()[0];
    assert_eq!(run.total_ms, Some(124_200.));
    assert!(run.steps.is_empty());
}

#[test]
fn msbuild_utf16_performance_summary_keeps_scopes_separate_and_respects_elapsed() {
    let dir = Fixture::new();
    let encoded: Vec<u8> = std::iter::once(0xfeff)
        .chain(MSBUILD.encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect();
    let batch = files(&[
        dir.write("msbuild.log", encoded),
        dir.write("npm-timing.json", NPM),
    ])
    .unwrap();
    let run = &batch.runs[0];
    assert_eq!(run.source, Source::MsBuild);
    assert_eq!(run.total_ms, Some(1510.));
    assert_eq!(run.steps.len(), 6);
    assert_eq!(run.metric(Some("Project / Editor.csproj")), Some(1240.));
    assert_eq!(
        run.metric(Some("Project Evaluation / Editor.csproj")),
        Some(17.)
    );
    assert_eq!(run.metric(Some("Target / CoreCompile")), Some(841.));
    assert_eq!(run.steps[4].calls, 4);
    assert_eq!(batch.runs[1].source, Source::Npm);
    let no_total = &parse("1>Task Performance Summary:\n1>  1,5 ms Copy 3 calls", "t").unwrap()[0];
    assert_eq!(no_total.basis, Basis::Missing);
    assert_eq!(no_total.metric(Some("Task / Copy")), Some(1.5));
    let terminal = &parse("Restore complete (0.2s)\n  Editor succeeded (1.2s) → bin\\Editor.dll\nBuild succeeded in 1.6s", "terminal").unwrap()[0];
    assert_eq!(terminal.metric(Some("Editor")), Some(1200.));
    assert_eq!(terminal.total_ms, Some(1600.));
}

#[test]
fn npm_timer_json_debug_logs_and_node_tool_summaries() {
    let old = &parse(NPM, "npm-a").unwrap()[0];
    assert_eq!(old.total_ms, Some(1384.));
    assert_eq!(old.steps.len(), 3);
    assert_eq!(old.metric(Some("command:run")), Some(1323.));
    let debug = "0 verbose cli node.exe npm-cli.js\n4 timing npm:load Completed in 150ms\nnpm timing command:run Completed in 1733ms\nnpm timing npm Completed in 1912ms";
    let current = &parse(debug, "npm-b").unwrap()[0];
    assert_eq!(current.total_ms, Some(1912.));
    let nested = &parse(
        "✓ built in 1.3s\nnpm timing command:run Completed in 1733ms",
        "partial",
    )
    .unwrap()[0];
    assert_eq!(nested.basis, Basis::Missing);
    let changes = Comparison::between(old, current, Gates::default());
    assert!(!changes.chronological);
    assert_eq!(changes.earliest.as_ref().unwrap().name, "npm:load");
    assert_eq!(changes.rows[changes.by_impact()[0]].name, "command:run");
    for (line, ms) in [
        ("✓ built in 1.3s", 1300.),
        ("webpack 5.92.0 compiled successfully in 310 ms", 310.),
        ("⚡ Done in 13ms", 13.),
    ] {
        assert_eq!(parse(line, "node").unwrap()[0].total_ms, Some(ms));
    }
}

#[test]
fn regressions_use_both_gates_and_first_start_not_largest_delta() {
    let runs = parse(CSV, "fallback").unwrap();
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0].commit, "104ab3");
    assert_eq!(runs[0].steps[0].start_ms, Some(420.));
    let diff = Comparison::between(&runs[0], &runs[1], Gates::default());
    assert_eq!(diff.regressions, 3);
    assert!(diff.chronological);
    assert_eq!(diff.earliest.as_ref().unwrap().name, "resolve, deps");
    assert_eq!(diff.rows[diff.by_impact()[0]].name, "compile");
    assert_eq!(diff.rows[1].percent(), "+75.0%");
    assert_eq!(diff.rows[2].percent(), "from 0");
    assert_eq!(diff.rows[3].status, Status::Added);
    assert_eq!(diff.rows[4].status, Status::Removed);
    let gated = Comparison::between(
        &runs[0],
        &runs[1],
        Gates {
            percent: 74.,
            min_ms: 130.,
        },
    );
    assert_eq!(gated.regressions, 1);
    assert_eq!(gated.rows[0].status, Status::Slower);
    assert_eq!(gated.rows[2].status, Status::Slower);
    assert_eq!(
        difference(runs[0].total_ms.unwrap(), runs[1].total_ms.unwrap()),
        880.
    );
    assert_eq!(percent(1800., 2680.), "+48.9%");
    assert_eq!(
        Comparison::between(&runs[1], &runs[0], Gates::default()).rows[0].status,
        Status::Faster
    );
}

#[test]
fn structured_json_aggregates_repeated_steps_but_preserves_last_end() {
    let text = r#"{"runs":[
        {"run":"c1","commit":"aa25","unit":"s","steps":[
            {"name":"emit","duration":0.5,"start":0.25},
            {"name":"emit","duration_ms":100,"start_ms":920},
            {"name":"fetch","duration":"800us","start":0}]},
        {"run":"c2","steps":[{"name":"emit","duration_ms":123},{"name":"link","duration":"0.2s"}]}
    ]}"#;
    let batch = parse(text, "file").unwrap();
    assert_eq!(batch[0].basis, Basis::LastEnd);
    assert_eq!(batch[0].total_ms, Some(1020.));
    assert_eq!(batch[0].steps[0].calls, 2);
    assert_eq!(batch[0].steps[0].start_ms, Some(250.));
    assert_eq!(batch[0].metric(Some("emit")), Some(600.));
    assert_eq!(batch[0].metric(Some("fetch")), Some(0.8));
    assert_eq!(batch[1].total_ms, Some(323.));
    assert_eq!(batch[1].basis, Basis::Sum);
    assert_eq!(Units::Seconds.time(1234.), "1.234 s");
    assert_eq!(duration("1h 2m 3.5s", "ms").unwrap(), 3_723_500.);
    let unlabeled = r#"{"runs":[{"steps":[{"step":"link","duration_ms":9}]},{"steps":[{"step":"link","duration_ms":10}]}]}"#;
    let runs = parse(unlabeled, "file").unwrap();
    assert_eq!(
        runs.iter().map(|run| run.total_ms).collect::<Vec<_>>(),
        [Some(9.), Some(10.)]
    );
}

#[test]
fn local_history_roundtrips_labels_gaps_selections_and_safe_export() {
    let dir = Fixture::new();
    let file = dir.0.join("history.json");
    let batch = parse(CSV, "fallback").unwrap();
    let mut labels: Vec<_> = batch.iter().map(Labels::from).collect();
    labels[1].id = "nightly-2".into();
    labels[1].commit = "branch/desktop".into();
    let history = History::load(&file)
        .unwrap()
        .appended(&batch, &labels)
        .unwrap();
    history.save(&file).unwrap();
    let history = History::load(&file).unwrap();
    let timings = |step, query: &str| {
        history
            .trend(step, query)
            .into_iter()
            .map(|(_, t)| t)
            .collect::<Vec<_>>()
    };
    assert_eq!(timings(None, ""), [Some(1800.), Some(2680.)]);
    assert_eq!(timings(Some("retired"), ""), [Some(90.), None]);
    assert_eq!(timings(Some("compile"), "DESKTOP"), [Some(2050.)]);
    assert_eq!(history.get("nightly-2").unwrap().commit, "branch/desktop");
    assert!(history.appended(&batch, &labels).is_err());
    let mut prefs = Preferences::default();
    prefs.reconcile(&history);
    assert_eq!(prefs.current, "nightly-2");
    prefs.select("r42", false);
    assert_eq!(prefs.baseline, "nightly-2");
    let export = dir.0.join("copy.json");
    history.export(&export).unwrap();
    assert!(history.export(&export).is_err());
    let loaded = files(&[export]).unwrap();
    assert_eq!(loaded.runs[1].steps[0].duration_ms, 2050.);
    history.without("nightly-2").unwrap().save(&file).unwrap();
    assert_eq!(History::load(&file).unwrap().runs.len(), 1);
    dir.write("history.json", b"not valid");
    assert!(History::load(&file).is_err());
}

#[test]
fn pasteable_readme_examples_parse_and_explain_the_example_regression() {
    let examples = include_str!("..\\README.md")
        .split("```")
        .skip(1)
        .step_by(2);
    for block in examples {
        let (language, text) = block.split_once('\n').unwrap();
        if language.trim() == "powershell" {
            continue;
        }
        let runs = parse(text, "paste").unwrap();
        if language.trim() == "csv" {
            let comparison = Comparison::between(&runs[0], &runs[1], Gates::default());
            assert_eq!(comparison.earliest.unwrap().name, "resolve, deps");
        } else {
            assert!(runs[0].total_ms.is_some());
            assert!(!runs[0].steps.is_empty());
        }
    }
}

#[test]
fn bad_rows_or_conflicting_totals_reject_the_whole_import() {
    for text in [
        "step,duration_ms\ncompile,200\nlink,-20",
        "step,duration,unit\ncompile,1000,fortnights",
        "run,step,duration_ms,total_ms\nr,compile,20,30\nr,link,10,60",
        "run,commit,step,duration_ms\nr,new,link,1\nr,old,compile,20",
        r#"{"steps":[{"name":"compile","duration_ms":"NaN"}]}"#,
        "Not a build timing report",
        "Compiling canvas v1.0.0",
        "Time Elapsed 00:00:01.0\nnpm timing npm Completed in 100ms",
    ] {
        assert!(parse(text, "x").is_err(), "Accepted: {text}");
    }
}

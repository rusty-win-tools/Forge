mod views;

use crate::{
    compare::{Comparison, Gates},
    history::{HISTORY_FILE, History, Labels, Preferences, SETTINGS_FILE},
    import,
    timing::{Run, Units},
};
use anyhow::{Result, ensure};
use pulse_ui::{Latest, Palette, Shell, eframe, egui::*, *};
use rfd::FileDialog;
use std::{path::PathBuf, sync::Arc};

const HISTORY: usize = 0;
const COMPARE: usize = 1;
const STEPS: usize = 2;
const IMPORT: usize = 3;
const NAV: &[(&str, &str)] = &[
    ("\u{e9d2}", "History"),
    ("\u{e8ab}", "Compare"),
    ("\u{e8fd}", "Steps"),
    ("\u{e8b5}", "Import"),
];

enum Job {
    Open,
    Files(Vec<PathBuf>),
    Paste(String),
    Append(Arc<Vec<Run>>, Vec<Labels>),
    Remove(String),
    Export(PathBuf),
}

enum Update {
    Opened(History, Preferences),
    Preview(import::Batch),
    Changed(History, bool),
    Exported(PathBuf),
}

fn run_job(job: Job, dir: PathBuf, history: Arc<History>) -> Result<Update> {
    let path = dir.join(HISTORY_FILE);
    match job {
        Job::Open => Ok(Update::Opened(
            History::load(&path)?,
            Preferences::load(&dir.join(SETTINGS_FILE)),
        )),
        Job::Files(paths) => Ok(Update::Preview(import::files(&paths)?)),
        Job::Paste(text) => {
            ensure!(
                text.len() <= import::MAX_PASTE,
                "Paste up to 1 MiB, or choose a file instead."
            );
            let runs = import::parse(&text, "pasted-run")?;
            Ok(Update::Preview(import::Batch {
                origins: vec!["Pasted timing text".into(); runs.len()],
                runs,
            }))
        }
        Job::Append(runs, labels) => {
            let updated = history.appended(&runs, &labels)?;
            updated.save(&path)?;
            Ok(Update::Changed(updated, true))
        }
        Job::Remove(id) => {
            let updated = history.without(&id)?;
            updated.save(&path)?;
            Ok(Update::Changed(updated, false))
        }
        Job::Export(path) => {
            history.export(&path)?;
            Ok(Update::Exported(path))
        }
    }
}

struct Preview {
    runs: Arc<Vec<Run>>,
    origins: Vec<String>,
    labels: Vec<Labels>,
    selected: usize,
}

struct DiffView {
    baseline: String,
    current: String,
    gates: Gates,
    result: Comparison,
    impact: Vec<usize>,
}

pub struct Dashboard {
    shell: Shell,
    page: usize,
    history: Arc<History>,
    ready: bool,
    preferences: Preferences,
    persisted: Preferences,
    incoming: Arc<Latest<Result<Update>>>,
    busy: Option<&'static str>,
    error: String,
    paste: String,
    preview: Option<Preview>,
    confirm_remove: Option<String>,
    query: String,
    metric: Option<String>,
    diff: Option<DiffView>,
    regressions_only: bool,
    impact_order: bool,
    longest_first: bool,
}

impl Dashboard {
    pub fn new(cc: &eframe::CreationContext<'_>, shell: Shell) -> Self {
        let mut dashboard = Self {
            shell,
            page: HISTORY,
            history: Arc::new(History::default()),
            ready: false,
            preferences: Preferences::default(),
            persisted: Preferences::default(),
            incoming: Latest::new(&cc.egui_ctx),
            busy: None,
            error: String::new(),
            paste: String::new(),
            preview: None,
            confirm_remove: None,
            query: String::new(),
            metric: None,
            diff: None,
            regressions_only: false,
            impact_order: true,
            longest_first: true,
        };
        dashboard.start(Job::Open);
        dashboard
    }

    fn start(&mut self, job: Job) {
        if self.busy.is_some() {
            return;
        }
        self.error.clear();
        self.busy = Some(match &job {
            Job::Open => "Opening local history…",
            Job::Paste(_) | Job::Files(_) => "Reading timing records and normalizing units…",
            Job::Append(_, _) | Job::Remove(_) => "Saving history…",
            Job::Export(_) => "Writing JSON…",
        });
        let incoming = self.incoming.clone();
        let dir = self.shell.dir.clone();
        let history = self.history.clone();
        if let Err(e) = std::thread::Builder::new()
            .name("timings".into())
            .spawn(move || incoming.post(run_job(job, dir, history)))
        {
            self.busy = None;
            self.error = e.to_string();
        }
    }

    fn receive(&mut self) {
        let Some(result) = self.incoming.take() else {
            return;
        };
        self.busy = None;
        match result {
            Err(error) => self.error = format!("{error:#}"),
            Ok(Update::Opened(history, prefs)) => {
                self.history = Arc::new(history);
                self.ready = true;
                self.persisted = prefs.clone();
                self.preferences = prefs;
                self.preferences.reconcile(&self.history);
            }
            Ok(Update::Preview(import::Batch { runs, origins })) => {
                let labels = runs.iter().map(Labels::from).collect();
                self.preview = Some(Preview {
                    runs: Arc::new(runs),
                    origins,
                    labels,
                    selected: 0,
                });
                self.page = IMPORT;
                self.paste.clear();
                self.query.clear();
            }
            Ok(Update::Changed(history, imported)) => {
                self.history = Arc::new(history);
                if imported {
                    self.preferences.current.clear();
                    self.preview = None;
                    self.shell.notice("Imported into local history.");
                } else {
                    self.shell
                        .notice("Removed from local history. Source files were not changed.");
                }
                self.preferences.reconcile(&self.history);
                self.diff = None;
                self.metric = None;
                self.query.clear();
                self.page = HISTORY;
            }
            Ok(Update::Exported(path)) => self.shell.notice(format!("Saved {}", path.display())),
        }
    }

    fn choose(&mut self) {
        if self.preview.is_some() {
            self.page = IMPORT;
            return;
        }
        if let Some(paths) = FileDialog::new()
            .set_title("Choose timing reports or logs")
            .add_filter(
                "Timing reports",
                &["html", "htm", "log", "txt", "json", "jsonl", "csv", "tsv"],
            )
            .add_filter("All files", &["*"])
            .pick_files()
        {
            self.start(Job::Files(paths));
        }
    }

    fn export(&mut self) {
        if let Some(path) = FileDialog::new()
            .set_title("Export all runs as Forge JSON")
            .add_filter("JSON", &["json"])
            .set_file_name("forge-history.json")
            .save_file()
        {
            self.start(Job::Export(path));
        }
    }

    fn shortcuts(&mut self, ctx: &Context) {
        if !self.ready || self.busy.is_some() || self.confirm_remove.is_some() {
            return;
        }
        let files = dropped(ctx);
        let ctrl = |key| ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, key));
        if !files.is_empty() {
            if self.preview.is_some() {
                self.page = IMPORT;
                self.shell
                    .notice("Save or cancel this preview before dropping another file.");
            } else {
                self.start(Job::Files(files));
            }
        } else if ctrl(Key::O) {
            self.choose();
        } else if ctrl(Key::I) {
            self.page = IMPORT;
        } else if ctrl(Key::S) && !self.history.runs.is_empty() {
            self.export();
        }
    }

    fn toolbar(&mut self, ui: &mut Ui, t: Palette) {
        let title = match self.page {
            HISTORY => "Build history",
            COMPARE => "Regressions",
            STEPS => "Step timings",
            _ => "Import timings",
        };
        header(ui, title, |ui| {
            ui.add_enabled_ui(self.ready && self.busy.is_none(), |ui| {
                if self.preview.is_none() || self.page != IMPORT {
                    let label = if self.preview.is_some() {
                        "Review import"
                    } else {
                        "Import files…"
                    };
                    if primary(ui, t, label).on_hover_text("Ctrl+O").clicked() {
                        self.choose();
                    }
                }
                if !self.history.runs.is_empty()
                    && glyph_button(ui, "\u{e74e}", "Export all runs to JSON  (Ctrl+S)").clicked()
                {
                    self.export();
                }
                ComboBox::from_id_salt("units")
                    .width(78.)
                    .selected_text(self.preferences.units.label())
                    .show_ui(ui, |ui| {
                        for unit in Units::ALL {
                            ui.selectable_value(&mut self.preferences.units, unit, unit.label());
                        }
                    })
                    .response
                    .on_hover_text("Display units; source timings are normalized to milliseconds.");
                ui.label(small(t, "Units"));
            });
        });
    }

    fn remove_dialog(&mut self, ctx: &Context, t: Palette) {
        let Some(id) = self.confirm_remove.clone() else {
            return;
        };
        let mut remove = false;
        if dialog(ctx, t, "Remove run from history?", |ui| {
            ui.label(RichText::new(&id).font(bold(BODY)));
            ui.label("This deletes the local timing record, not the original log. Export first if you need a backup.");
            ui.horizontal(|ui| {
                let cancel = ui.button("Cancel").clicked();
                remove = ui
                    .button(RichText::new("Remove run").color(t.danger))
                    .clicked();
                cancel || remove
            })
            .inner
        }) {
            self.confirm_remove = None;
            if remove {
                self.start(Job::Remove(id));
            }
        }
    }

    fn front(&mut self, ui: &mut Ui, t: Palette) {
        if !self.ready {
            if self.busy.is_none() {
                panel(ui, t, |ui| {
                    ui.label(section("History was not opened"));
                    ui.label("No data will be overwritten. Check permissions or move the unreadable history file aside before retrying.");
                    ui.label(small(
                        t,
                        self.shell.dir.join(HISTORY_FILE).display().to_string(),
                    ));
                    if ui.button("Retry").clicked() {
                        self.start(Job::Open);
                    }
                });
            }
            return;
        }
        if self.page == IMPORT {
            self.import_ui(ui, t);
            return;
        }
        let history = self.history.clone();
        if history.runs.is_empty() {
            self.welcome(ui, t);
            return;
        }
        self.pair(ui, t, &history);
        match self.page {
            COMPARE => self.comparison(ui, t, &history),
            STEPS => self.steps(ui, t, &history),
            _ => self.timeline(ui, t, &history),
        }
    }
}

impl eframe::App for Dashboard {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.receive();
        let previous = self.page;
        self.shortcuts(ctx);
        self.shell.nav(
            ctx,
            &mut self.page,
            NAV,
            "Ctrl+O   Files\nCtrl+I   Paste\nCtrl+S   Export",
        );
        if previous != self.page {
            self.query.clear();
        }
        let t = self.shell.t;
        body(t).show(ctx, |ui| {
            self.toolbar(ui, t);
            if let Some(progress) = self.busy {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(progress);
                });
            }
            ScrollArea::vertical()
                .id_salt(("view", self.page))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if !self.error.is_empty() {
                        panel(ui, t, |ui| {
                            ui.add(Label::new(RichText::new(&self.error).color(t.danger)).wrap());
                            if self.ready && ui.button("Dismiss").clicked() {
                                self.error.clear();
                            }
                        });
                    }
                    ui.add_enabled_ui(self.busy.is_none(), |ui| self.front(ui, t));
                });
        });
        self.remove_dialog(ctx, t);
        if self.ready
            && self.preferences != self.persisted
            && !ctx.input(|i| i.pointer.primary_down())
        {
            if let Err(e) = self.preferences.save(&self.shell.dir.join(SETTINGS_FILE)) {
                self.shell
                    .notice(format!("Could not save display settings: {e}"));
            }
            self.persisted = self.preferences.clone();
        }
        self.shell.finish(ctx);
    }
}

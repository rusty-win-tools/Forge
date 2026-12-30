use super::*;
use crate::{
    compare::{Status, difference, percent},
    timing::{Basis, MAX_LABEL, Source},
};

const STEP_GUIDE: &str = "Names match exactly. Repeated steps are summed; overlapping timers are not additive wall time.";

impl Dashboard {
    pub(super) fn welcome(&mut self, ui: &mut Ui, t: Palette) {
        panel(ui, t, |ui| {
            ui.add_space(8.);
            badge(ui, t, "BUILD TIMINGS  /  LOCAL ONLY");
            ui.heading("Where did the build slow down?");
            ui.label("Drop timing reports here, label each run and compare it with a baseline. Forge reads captured output; it never starts a build.");
            ui.horizontal_wrapped(|ui| {
                if primary(ui, t, "Choose timing files…").clicked() {
                    self.choose();
                }
                if ui.button("Paste output or CSV").clicked() {
                    self.page = IMPORT;
                }
            });
            ui.add_space(8.);
        });
        guidance(ui, t);
    }

    pub(super) fn pair(&mut self, ui: &mut Ui, t: Palette, history: &History) {
        let width = ((ui.available_width() - 208.) / 2.).max(105.);
        ui.horizontal(|ui| {
            for baseline in [true, false] {
                if !baseline
                    && ui
                        .add_enabled(history.runs.len() > 1, Button::new("Swap"))
                        .clicked()
                {
                    std::mem::swap(
                        &mut self.preferences.current,
                        &mut self.preferences.baseline,
                    );
                }
                ui.label(small(t, if baseline { "Baseline" } else { "Current" }));
                let selected = if baseline {
                    &self.preferences.baseline
                } else {
                    &self.preferences.current
                };
                let title = if selected.is_empty() {
                    "Need a second run"
                } else {
                    selected
                };
                let mut chosen = None;
                ui.add_enabled_ui(!baseline || history.runs.len() > 1, |ui| {
                    ComboBox::from_id_salt(("run", baseline))
                        .width(width)
                        .truncate()
                        .selected_text(title)
                        .show_ui(ui, |ui| {
                            for run in history.runs.iter().rev() {
                                let name = if run.commit.is_empty() {
                                    run.id.clone()
                                } else {
                                    format!("{}  ·  {}", run.id, run.commit)
                                };
                                if ui.selectable_label(run.id == *selected, name).clicked() {
                                    chosen = Some(run.id.as_str());
                                }
                            }
                        });
                });
                if let Some(id) = chosen {
                    self.preferences.select(id, baseline);
                }
            }
        });
    }

    pub(super) fn timeline(&mut self, ui: &mut Ui, t: Palette, history: &History) {
        let units = self.preferences.units;
        let series = history.trend(self.metric.as_deref(), &self.query);
        panel(ui, t, |ui| {
            ui.horizontal(|ui| {
                if self.metric.is_some() && ui.button("All build totals").clicked() {
                    self.metric = None;
                }
                let title = self.metric.as_deref().unwrap_or("Overall build time");
                ui.add(Label::new(section(title)).truncate())
                    .on_hover_text(title);
            });
            let current = history
                .get(&self.preferences.current)
                .and_then(|r| r.metric(self.metric.as_deref()));
            let baseline = history
                .get(&self.preferences.baseline)
                .and_then(|r| r.metric(self.metric.as_deref()));
            totals(ui, t, units, baseline, current);
            if self.metric.is_none() && series.iter().any(|(run, _)| run.basis != Basis::Reported) {
                ui.label(small(
                    t,
                    "Some totals are estimated or missing. Hover over a run for its timing source.",
                ));
            }
            if let Some(id) = chart(ui, t, &series, &self.preferences) {
                self.preferences.select(id, false);
            }
            ui.label(small(t, "Oldest import → newest   ·   select a point for current   ·   missing values leave gaps"));
        });
        let runs: Vec<_> = series.iter().rev().map(|&(run, _)| run).collect();
        filter_bar(
            ui,
            t,
            &mut self.query,
            "Filter chart and table by run, commit or tool",
            &format!("{} runs", runs.len()),
        );
        ui.horizontal_wrapped(|ui| {
            if ui.button("Current steps").clicked() {
                self.query.clear();
                self.page = STEPS;
            }
            if ui
                .add_enabled(history.runs.len() > 1, Button::new("Compare runs"))
                .clicked()
            {
                self.query.clear();
                self.page = COMPARE;
            }
            if ui.button("Remove current…").clicked() {
                self.confirm_remove = Some(self.preferences.current.clone());
            }
            ui.label(small(t, "Select a row to change current."));
        });
        row(
            ui,
            t,
            &[
                ("Run", 0.26, Align::Min),
                ("Commit", 0.18, Align::Min),
                ("Tool", 0.16, Align::Min),
                ("Steps", 0.11, Align::Max),
                ("Overall", 0.16, Align::Max),
                ("Role", 0.13, Align::Min),
            ],
            true,
            false,
        );
        let height = table_height(ui);
        ScrollArea::vertical()
            .id_salt("runs")
            .max_height(height)
            .show_rows(ui, ROW, runs.len(), |ui, range| {
                for i in range {
                    let run = runs[i];
                    let current = run.id == self.preferences.current;
                    let role = if current {
                        "Current"
                    } else if run.id == self.preferences.baseline {
                        "Base"
                    } else {
                        ""
                    };
                    let timing = units.optional(run.total_ms);
                    let count = run.steps.len().to_string();
                    if row(
                        ui,
                        t,
                        &[
                            (&run.id, 0.26, Align::Min),
                            (&run.commit, 0.18, Align::Min),
                            (run.source.label(), 0.16, Align::Min),
                            (&count, 0.11, Align::Max),
                            (&timing, 0.16, Align::Max),
                            (role, 0.13, Align::Min),
                        ],
                        false,
                        current,
                    )
                    .on_hover_text(format!(
                        "{}\n{}\n{} · {}",
                        run.id,
                        run.commit,
                        timing,
                        run.basis.label()
                    ))
                    .clicked()
                    {
                        self.preferences.select(&run.id, false);
                    }
                }
            });
        if runs.is_empty() {
            ui.label(small(t, "No runs match the filter."));
        }
    }

    pub(super) fn steps(&mut self, ui: &mut Ui, t: Palette, history: &History) {
        let Some(current) = history.get(&self.preferences.current) else {
            return;
        };
        panel(ui, t, |ui| {
            run_summary(ui, t, current, self.preferences.units);
            if !current.commit.is_empty() {
                property(ui, t, "Commit", &current.commit);
            }
            ui.label(small(t, STEP_GUIDE));
        });
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut self.longest_first, "Longest first");
            ui.label(small(t, "Select a step to trace its history."));
        });
        if let Some(name) = step_table(
            ui,
            t,
            current,
            self.preferences.units,
            &mut self.query,
            self.longest_first,
        ) {
            self.trace(name);
        }
    }

    fn trace(&mut self, name: String) {
        self.metric = Some(name);
        self.page = HISTORY;
        self.query.clear();
    }

    pub(super) fn comparison(&mut self, ui: &mut Ui, t: Palette, history: &History) {
        let (Some(old), Some(new)) = (
            history.get(&self.preferences.baseline),
            history.get(&self.preferences.current),
        ) else {
            empty(
                ui,
                t,
                "\u{e8ab}",
                "Add a second build",
                "Import another timing report to compare step and overall changes.",
            );
            return;
        };
        let units = self.preferences.units;
        let gates = &mut self.preferences.gates;
        ui.horizontal_wrapped(|ui| {
            ui.label("Flag increases of at least");
            ui.add(
                DragValue::new(&mut gates.percent)
                    .range(0.0..=10_000.)
                    .speed(0.5)
                    .suffix(" %"),
            );
            ui.label("and");
            ui.add(
                DragValue::new(&mut gates.min_ms)
                    .range(0.0..=86_400_000.)
                    .speed(5.)
                    .suffix(" ms"),
            );
            if ui.button("Reset").clicked() {
                *gates = Gates::default();
            }
        });
        if self
            .diff
            .as_ref()
            .is_none_or(|v| v.current != new.id || v.baseline != old.id || v.gates != *gates)
        {
            let result = Comparison::between(old, new, *gates);
            let impact = result.by_impact();
            self.diff = Some(DiffView {
                baseline: old.id.clone(),
                current: new.id.clone(),
                gates: *gates,
                result,
                impact,
            });
        }
        let view = self.diff.as_ref().unwrap();
        let comparison = &view.result;
        let mut trace = None;
        panel(ui, t, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(section("Overall"));
                badge(ui, t, &format!("{} regressions", comparison.regressions));
            });
            totals(ui, t, units, old.total_ms, new.total_ms);
            ui.label(small(
                t,
                format!(
                    "Baseline: {} ({})   /   Current: {} ({})",
                    old.id,
                    old.basis.label(),
                    new.id,
                    new.basis.label()
                ),
            ));
            if old.basis != new.basis || old.source != new.source {
                ui.colored_label(
                    t.warning,
                    "Tool or total type differs. Check whether these measurements are comparable.",
                );
            }
            if let Some(step) = &comparison.earliest {
                ui.separator();
                let title = if comparison.chronological {
                    format!(
                        "Earliest regression   ·   start {}",
                        units.optional(step.start)
                    )
                } else {
                    "First listed regression   ·   start times unavailable".into()
                };
                ui.label(small(t, title));
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(&step.name).font(bold(SECTION)));
                    ui.colored_label(
                        t.danger,
                        format!(
                            "{}  ({})",
                            units.delta(step.delta().unwrap_or_default()),
                            step.percent()
                        ),
                    );
                    if ui.button("Trend").clicked() {
                        trace = Some(step.name.clone());
                    }
                });
            } else {
                ui.label(small(t, "No shared step crossed both thresholds. New and missing steps are shown separately."));
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut self.regressions_only, "Regressions only");
            ui.checkbox(&mut self.impact_order, "Largest increase first");
            ui.label(small(t, "Select a step for its trend."));
        });
        let mut filter = TextFilter::new(&self.query);
        let rows: Vec<_> = (0..comparison.rows.len())
            .map(|i| {
                let idx = if self.impact_order { view.impact[i] } else { i };
                &comparison.rows[idx]
            })
            .filter(|r| {
                (!self.regressions_only || r.status == Status::Regression)
                    && filter.matches(&r.name)
            })
            .collect();
        filter_bar(
            ui,
            t,
            &mut self.query,
            "Find a build step",
            &format!("{} steps", rows.len()),
        );
        row(
            ui,
            t,
            &[
                ("Step", 0.3, Align::Min),
                ("Baseline", 0.15, Align::Max),
                ("Current", 0.15, Align::Max),
                ("Change", 0.15, Align::Max),
                ("%", 0.1, Align::Max),
                ("Result", 0.15, Align::Min),
            ],
            true,
            false,
        );
        ScrollArea::vertical()
            .id_salt("diffs")
            .max_height(table_height(ui))
            .show_rows(ui, ROW, rows.len(), |ui, range| {
                for i in range {
                    let change = rows[i];
                    let before = units.optional(change.before);
                    let after = units.optional(change.after);
                    let delta = change
                        .delta()
                        .map_or_else(|| "—".into(), |d| units.delta(d));
                    let pct = change.percent();
                    let result = change.status.label();
                    let response = row(
                        ui,
                        t,
                        &[
                            (&change.name, 0.3, Align::Min),
                            (&before, 0.15, Align::Max),
                            (&after, 0.15, Align::Max),
                            (&delta, 0.15, Align::Max),
                            (&pct, 0.1, Align::Max),
                            (result, 0.15, Align::Min),
                        ],
                        false,
                        false,
                    );
                    let color = match change.status {
                        Status::Regression => t.danger,
                        Status::Faster => t.accent,
                        Status::Slower => t.warning,
                        _ => t.line,
                    };
                    let marker =
                        Rect::from_min_size(response.rect.min + vec2(0., 8.), vec2(3., ROW - 16.));
                    ui.painter().rect_filled(marker, 2, color);
                    let hint = format!(
                        "{}\n{before} → {after}\n{result}  ·  {delta}  ·  {pct}\nCurrent start: {}",
                        change.name,
                        units.optional(change.start)
                    );
                    if response.on_hover_text(hint).clicked() {
                        trace = Some(change.name.clone());
                    }
                }
            });
        if rows.is_empty() {
            ui.label(small(
                t,
                "No matching steps. Check the filters or import a report with step timings.",
            ));
        }
        ui.label(small(t, STEP_GUIDE));
        if let Some(name) = trace {
            self.trace(name);
        }
    }

    pub(super) fn import_ui(&mut self, ui: &mut Ui, t: Palette) {
        let Some(preview) = self.preview.as_mut() else {
            panel(ui, t, |ui| {
                ui.label(section("Paste a log, CSV or JSON"));
                ui.label("Or drop up to 16 files. Review run IDs and commit labels before saving. Nothing here is executed.");
                ui.add(
                    TextEdit::multiline(&mut self.paste)
                        .code_editor()
                        .desired_width(f32::INFINITY)
                        .char_limit(import::MAX_PASTE + 1)
                        .desired_rows(7)
                        .hint_text("run,commit,step,duration_ms,start_ms,total_ms"),
                );
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(!self.paste.trim().is_empty(), Button::new("Preview text"))
                        .clicked()
                    {
                        self.start(Job::Paste(self.paste.clone()));
                    }
                    if ui.button("Clear").clicked() {
                        self.paste.clear();
                    }
                    ui.label(small(t, "Up to 1 MiB pasted, or 32 MiB per file."));
                });
            });
            guidance(ui, t);
            return;
        };
        let mut save = false;
        let mut cancel = false;
        panel(ui, t, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(section("Review before saving"));
                badge(
                    ui,
                    t,
                    &format!("{} of {} runs", preview.selected + 1, preview.runs.len()),
                );
                if preview.runs.len() > 1 {
                    ComboBox::from_id_salt("preview")
                        .width(200.)
                        .truncate()
                        .selected_text(&preview.labels[preview.selected].id)
                        .show_ui(ui, |ui| {
                            for (i, label) in preview.labels.iter().enumerate() {
                                if ui
                                    .selectable_label(
                                        preview.selected == i,
                                        format!("{}   {}", i + 1, label.id),
                                    )
                                    .clicked()
                                {
                                    preview.selected = i;
                                    self.query.clear();
                                }
                            }
                        });
                }
            });
            let origin = &preview.origins[preview.selected];
            ui.add(Label::new(small(t, origin)).truncate())
                .on_hover_text(origin);
            let label = &mut preview.labels[preview.selected];
            ui.columns(2, |columns| {
                columns[0].label(small(t, "Run ID · required and unique"));
                columns[0].add(
                    TextEdit::singleline(&mut label.id)
                        .char_limit(MAX_LABEL)
                        .desired_width(f32::INFINITY),
                );
                columns[1].label(small(t, "Commit or revision · optional"));
                columns[1].add(
                    TextEdit::singleline(&mut label.commit)
                        .char_limit(MAX_LABEL)
                        .desired_width(f32::INFINITY),
                );
            });
            run_summary(
                ui,
                t,
                &preview.runs[preview.selected],
                self.preferences.units,
            );
            let check = self.history.check_labels(&preview.labels);
            if let Err(e) = &check {
                ui.colored_label(t.warning, format!("{e:#}"));
            }
            ui.horizontal_wrapped(|ui| {
                let title = if preview.runs.len() == 1 {
                    "Save run".into()
                } else {
                    format!("Save all {} runs", preview.runs.len())
                };
                ui.add_enabled_ui(check.is_ok(), |ui| {
                    save = primary(ui, t, &title).clicked();
                });
                cancel = ui.button("Cancel preview").clicked();
                ui.label(small(
                    t,
                    "Only run labels and parsed timing records are kept.",
                ));
            });
        });
        ui.label(small(
            t,
            "Preview in source order. Filters do not affect the import.",
        ));
        let selected = &preview.runs[preview.selected];
        step_table(
            ui,
            t,
            selected,
            self.preferences.units,
            &mut self.query,
            false,
        );
        if save {
            let job = Job::Append(preview.runs.clone(), preview.labels.clone());
            self.start(job);
        } else if cancel {
            self.preview = None;
            self.query.clear();
        }
    }
}

fn guidance(ui: &mut Ui, t: Palette) {
    panel(ui, t, |ui| {
        ui.label(section("What to import"));
        for (tool, detail) in [
            (
                "Cargo",
                "cargo-timing.html from cargo build --timings. A normal Finished line gives only the total.",
            ),
            (
                "MSBuild",
                "Text output with -clp:PerformanceSummary and Time Elapsed, not a binary log.",
            ),
            (
                "Node / npm",
                "npm --timing JSON, timing completion lines or Vite, webpack and esbuild summaries.",
            ),
            (
                "CSV / JSON",
                "Name each step and duration. Add start times for chronological analysis and a total for overlapping work.",
            ),
        ] {
            ui.horizontal_top(|ui| {
                ui.add_sized(
                    [102., 22.],
                    Label::new(RichText::new(tool).color(t.accent).font(bold(BODY)))
                        .halign(Align::Min),
                );
                ui.add(Label::new(detail).wrap());
            });
        }
        ui.label(small(t, "Use one build per raw report. CSV and JSON can carry multiple run IDs. See README for working examples."));
    });
}

fn run_summary(ui: &mut Ui, t: Palette, run: &Run, units: Units) {
    ui.horizontal_wrapped(|ui| {
        badge(ui, t, run.source.label());
        ui.label(section(units.optional(run.total_ms)));
        ui.label(small(
            t,
            format!("{}   /   {} steps", run.basis.label(), run.steps.len()),
        ));
    });
    let note = if run.steps.is_empty() {
        "Overall only. Import a timing report with named steps for per-step analysis."
    } else if run.basis == Basis::Sum {
        "No reported total. Step sum assumes sequential work; provide total_ms for parallel builds."
    } else if run.basis == Basis::LastEnd {
        "No reported total. Showing the last timed step’s end, not additional work after it."
    } else if run.basis == Basis::Missing {
        "No overall time was reported. Nested or parallel timers are not summed."
    } else if matches!(run.source, Source::MsBuild | Source::Npm) {
        "Timers may overlap. Listing order is not necessarily execution order."
    } else {
        ""
    };
    if !note.is_empty() {
        ui.label(small(t, note));
    }
}

fn table_height(ui: &Ui) -> f32 {
    (ui.ctx().content_rect().height() - 380.).max(210.)
}

fn step_table(
    ui: &mut Ui,
    t: Palette,
    run: &Run,
    units: Units,
    query: &mut String,
    longest: bool,
) -> Option<String> {
    if run.steps.is_empty() {
        return None;
    }
    let mut filter = TextFilter::new(query);
    let mut steps: Vec<_> = run
        .steps
        .iter()
        .filter(|s| filter.matches(&s.name))
        .collect();
    if longest {
        steps.sort_by(|a, b| b.duration_ms.total_cmp(&a.duration_ms));
    }
    let max = steps.iter().map(|s| s.duration_ms).fold(0., f64::max);
    filter_bar(
        ui,
        t,
        query,
        "Find a build step",
        &format!("{} steps", steps.len()),
    );
    row(
        ui,
        t,
        &[
            ("Step", 0.5, Align::Min),
            ("Calls", 0.12, Align::Max),
            ("First start", 0.18, Align::Max),
            ("Duration", 0.2, Align::Max),
        ],
        true,
        false,
    );
    let mut chosen = None;
    ScrollArea::vertical()
        .id_salt(("steps", &run.id))
        .max_height(table_height(ui))
        .show_rows(ui, ROW, steps.len(), |ui, range| {
            for i in range {
                let step = steps[i];
                let start = units.optional(step.start_ms);
                let duration = units.time(step.duration_ms);
                let response = row(
                    ui,
                    t,
                    &[
                        (&step.name, 0.5, Align::Min),
                        (&step.calls.to_string(), 0.12, Align::Max),
                        (&start, 0.18, Align::Max),
                        (&duration, 0.2, Align::Max),
                    ],
                    false,
                    false,
                );
                if max > 0. {
                    let rect = response.rect;
                    let bar = Rect::from_min_size(
                        rect.left_bottom() + vec2(6., -3.),
                        vec2((rect.width() - 12.) * (step.duration_ms / max) as f32, 3.),
                    );
                    ui.painter().rect_filled(bar, 2, t.series[2]);
                }
                if response
                    .on_hover_text(format!(
                        "{}\n{duration}  /  {} calls  /  first start {start}",
                        step.name, step.calls
                    ))
                    .clicked()
                {
                    chosen = Some(step.name.clone());
                }
            }
        });
    if steps.is_empty() {
        ui.label(small(t, "No matching steps."));
    }
    chosen
}

fn totals(ui: &mut Ui, t: Palette, units: Units, baseline: Option<f64>, current: Option<f64>) {
    ui.horizontal_wrapped(|ui| {
        ui.label(small(t, "Baseline"));
        ui.label(RichText::new(units.optional(baseline)).font(bold(SECTION)));
        ui.label(small(t, "→ Current"));
        ui.label(RichText::new(units.optional(current)).font(bold(SECTION)));
        if let (Some(a), Some(b)) = (baseline, current) {
            let delta = difference(a, b);
            let color = if delta > 0. {
                t.danger
            } else if delta < 0. {
                t.accent
            } else {
                t.sub
            };
            ui.label(
                RichText::new(format!("{}  ({})", units.delta(delta), percent(a, b)))
                    .font(bold(BODY))
                    .color(color),
            );
        }
    });
}

fn chart<'a>(
    ui: &mut Ui,
    t: Palette,
    series: &[(&'a Run, Option<f64>)],
    prefs: &Preferences,
) -> Option<&'a str> {
    let max = series.iter().filter_map(|(_, ms)| *ms).reduce(f64::max);
    let Some(max) = max else {
        ui.label(small(
            t,
            "No matching measurements. Change the filter or select another step.",
        ));
        return None;
    };
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 128.), Sense::click());
    let draw = ui.painter_at(rect);
    draw.rect_filled(rect, RADIUS, t.surface);
    let graph = Rect::from_min_max(rect.min + vec2(100., 15.), rect.max - vec2(16., 15.));
    for (amount, y) in [
        (max, graph.top()),
        (max / 2., graph.center().y),
        (0., graph.bottom()),
    ] {
        draw.line_segment(
            [pos2(graph.left(), y), pos2(graph.right(), y)],
            Stroke::new(1_f32, t.line),
        );
        text(
            ui,
            Rect::from_center_size(pos2(rect.left() + 47., y), vec2(86., 22.)),
            &prefs.units.time(amount),
            FontId::proportional(CAPTION),
            t.sub,
            Align::Max,
        );
    }
    let last = series.len().saturating_sub(1);
    let x = |index: usize| {
        if last == 0 {
            graph.center().x
        } else {
            graph.left() + graph.width() * index as f32 / last as f32
        }
    };
    let mut previous = None;
    for (i, (run, item)) in series.iter().enumerate() {
        let Some(ms) = item else {
            previous = None;
            continue;
        };
        let y = if max > 0. {
            graph.bottom() - graph.height() * (*ms / max) as f32
        } else {
            graph.bottom()
        };
        let point = pos2(x(i), y);
        if let Some(prev) = previous {
            draw.line_segment([prev, point], Stroke::new(2_f32, t.series[2]));
        }
        let (color, radius) = if run.id == prefs.current {
            (t.accent, 6.)
        } else if run.id == prefs.baseline {
            (t.warning, 5.)
        } else {
            (t.series[2], if last > 64 { 2. } else { 3. })
        };
        draw.circle_filled(point, radius, color);
        previous = Some(point);
    }
    if let Some(pointer) = response.hover_pos() {
        let frac = ((pointer.x - graph.left()) / graph.width()).clamp(0., 1.);
        let i = (frac * last as f32).round() as usize;
        let (run, ms) = series[i];
        draw.vline(x(i), graph.y_range(), Stroke::new(1_f32, t.ink));
        let tip = format!(
            "{}  ·  {}\n{}\n{}\nBuild total: {}",
            run.id,
            run.source.label(),
            run.commit,
            prefs.units.optional(ms),
            run.basis.label()
        );
        if response.on_hover_text(tip).clicked() {
            return Some(&run.id);
        }
    }
    None
}

use crate::timing::{Builder, Run, Source, duration};
use anyhow::{Context, Result, bail, ensure};
use regex::Regex;
use serde::Deserialize;
use serde_json::Value;
use std::sync::LazyLock;

#[derive(Deserialize)]
struct CargoUnit {
    name: String,
    #[serde(default)]
    target: String,
    #[serde(alias = "dur")]
    duration: f64,
    start: Option<f64>,
}

fn cargo_html(data: &str, html: &str, id: &str) -> Result<Run> {
    // Deserialize only the first JSON array, never interpret the surrounding script.
    let units = Vec::<CargoUnit>::deserialize(&mut serde_json::Deserializer::from_str(data))
        .context("Cannot decode Cargo UNIT_DATA")?;
    let mut run = Builder::new(Source::Cargo, id);
    for unit in units {
        let target = unit.target.trim();
        let name = if target.is_empty() {
            unit.name
        } else if target.starts_with(&format!("{} ", unit.name)) {
            target.to_owned()
        } else {
            format!("{} {target}", unit.name)
        };
        run.step(
            &name,
            unit.duration * 1000.,
            unit.start.map(|s| s * 1000.),
            1,
        )?;
    }
    static TOTAL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)total\s+time:?\s*</t[hd]>\s*<td[^>]*>\s*([^<(]+)").unwrap()
    });
    if let Some(total) = TOTAL.captures(html) {
        run.total(duration(&total[1], "s")?)?;
    }
    run.finish()
}

pub fn cargo_events(text: &str) -> bool {
    text.contains("\"reason\"")
        && (text.contains("\"timing-info\"")
            || text.contains("\"timing\"")
            || text.contains("\"compiler-artifact\""))
}

fn cargo_event(line: &str, run: &mut Builder) -> Result<()> {
    let item: Value = serde_json::from_str(line).context("Invalid Cargo timing event")?;
    if !matches!(
        item.get("reason").and_then(Value::as_str),
        Some("timing-info" | "timing")
    ) {
        return Ok(());
    }
    let target = item
        .pointer("/target/name")
        .or_else(|| item.get("name"))
        .and_then(Value::as_str)
        .context("Cargo timing event has no target name")?;
    let package = item
        .get("package_id")
        .and_then(Value::as_str)
        .and_then(|s| s.rsplit('#').next())
        .and_then(|s| s.split_once('@'))
        .map(|(name, _)| name);
    let mut name = match package {
        Some(p) if p != target => format!("{p} / {target}"),
        _ => target.into(),
    };
    if let Some(kind) = item.pointer("/target/kind/0").and_then(Value::as_str) {
        name.push_str(&format!(" ({kind})"));
    }
    let duration = item
        .get("duration")
        .and_then(Value::as_f64)
        .context("Missing Cargo duration in seconds")?;
    let start = item
        .get("start")
        .map(|s| s.as_f64().context("Invalid Cargo start"))
        .transpose()?;
    run.step(&name, duration * 1000., start.map(|v| v * 1000.), 1)
}

struct Patterns {
    color: Regex,
    cargo_done: Regex,
    ms_section: Regex,
    ms_step: Regex,
    ms_total: Regex,
    dotnet_step: Regex,
    dotnet_total: Regex,
    npm_step: Regex,
    node: Regex,
}

static PATTERNS: LazyLock<Patterns> = LazyLock::new(|| {
    Patterns {
    color: Regex::new(r"\x1b\[[0-?]*[ -/]*[@-~]").unwrap(),
    cargo_done: Regex::new(r"(?i)\bFinished\s+.*\btarget\(s\)\s+in\s+(.+)$").unwrap(),
    ms_section: Regex::new(r"(?i)\b(Project Evaluation|Project|Target|Task)\s+Performance Summary:\s*$").unwrap(),
    ms_step: Regex::new(r"(?i)^\s*(?:[0-9]+>)?\s*([0-9]+(?:[.,][0-9]+)?\s*(?:ms|s))\s+(.+?)\s+([0-9]+)\s+calls?\s*$").unwrap(),
    ms_total: Regex::new(r"(?i)\bTime Elapsed\s+([0-9:.,]+)\s*$").unwrap(),
    dotnet_step: Regex::new(r"(?i)^\s*([\w .+-]+?)\s+(?:complete|succeeded|failed)\s*\(([0-9.,]+\s*(?:ms|s))\)").unwrap(),
    dotnet_total: Regex::new(r"(?i)\bBuild (?:succeeded|failed)(?: with .*?)? in ([0-9.,]+\s*(?:ms|s))\s*$").unwrap(),
    npm_step: Regex::new(r"(?i)\btiming\s+(.+?)\s+completed in\s+(.+?)\s*$").unwrap(),
    node: Regex::new(r"(?i)(webpack\b.*?\bcompiled.*?|(?:✓|✔)\s*built|⚡\s*done)\s+in\s+([0-9.,]+\s*(?:ms|s|m|min))\s*$").unwrap(),
}
});

#[derive(Default)]
struct Log<'a> {
    cargo: Option<Builder>,
    dotnet: Option<Builder>,
    npm: Option<Builder>,
    section: &'a str,
    node_tools: Vec<f64>,
    has_npm_timers: bool,
}

impl<'a> Log<'a> {
    fn line(&mut self, line: &'a str, id: &str) -> Result<()> {
        let p = &*PATTERNS;
        if line.starts_with('{') && line.contains("\"reason\"") && line.contains("\"timing") {
            return cargo_event(
                line,
                self.cargo
                    .get_or_insert_with(|| Builder::new(Source::Cargo, id)),
            );
        }
        if let Some(c) = p.cargo_done.captures(line) {
            self.cargo
                .get_or_insert_with(|| Builder::new(Source::Cargo, id))
                .total(duration(&c[1], "s")?)?;
            return Ok(());
        }
        if let Some(c) = p.ms_section.captures(line) {
            self.section = c.get(1).unwrap().as_str();
            return Ok(());
        }
        if !self.section.is_empty()
            && let Some(c) = p.ms_step.captures(line)
        {
            let label = c[2].trim();
            let name = if self.section.to_ascii_lowercase().starts_with("project") {
                label.rsplit(['\\', '/']).next().unwrap_or(label)
            } else {
                label
            };
            self.dotnet
                .get_or_insert_with(|| Builder::new(Source::MsBuild, id))
                .step(
                    &format!("{} / {name}", self.section),
                    duration(&c[1], "ms")?,
                    None,
                    c[3].parse()?,
                )?;
            return Ok(());
        }
        if let Some(c) = p
            .ms_total
            .captures(line)
            .or_else(|| p.dotnet_total.captures(line))
        {
            self.dotnet
                .get_or_insert_with(|| Builder::new(Source::MsBuild, id))
                .total(duration(&c[1], "s")?)?;
            return Ok(());
        }
        if let Some(c) = p.dotnet_step.captures(line) {
            self.dotnet
                .get_or_insert_with(|| Builder::new(Source::MsBuild, id))
                .step(c[1].trim(), duration(&c[2], "s")?, None, 1)?;
            return Ok(());
        }
        if let Some(c) = p.npm_step.captures(line) {
            let name = c[1].trim();
            let ms = duration(&c[2], "ms")?;
            self.has_npm_timers = true;
            let npm = self
                .npm
                .get_or_insert_with(|| Builder::new(Source::Npm, id));
            if name == "npm" {
                npm.total(ms)?;
            } else {
                npm.step(name, ms, None, 1)?;
            }
            return Ok(());
        }
        if let Some(c) = p.node.captures(line) {
            let tool = if c[1].to_ascii_lowercase().starts_with("webpack") {
                "webpack compile"
            } else if c[1].contains('⚡') {
                "esbuild"
            } else {
                "Vite build"
            };
            let ms = duration(&c[2], "ms")?;
            self.npm
                .get_or_insert_with(|| Builder::new(Source::Npm, id))
                .step(tool, ms, None, 1)?;
            self.node_tools.push(ms);
        }
        Ok(())
    }

    fn finish(mut self) -> Result<Run> {
        if let Some(npm) = &mut self.npm
            && !self.has_npm_timers
            && self.node_tools.len() == 1
        {
            npm.total(self.node_tools[0])?;
        }
        let mut runs = [self.cargo, self.dotnet, self.npm].into_iter().flatten();
        let Some(run) = runs.next() else {
            bail!(
                "No supported timings. Use Cargo --timings HTML, an MSBuild PerformanceSummary text log, npm --timing JSON, or CSV with step,duration_ms."
            );
        };
        ensure!(
            runs.next().is_none(),
            "More than one build tool family in this log. Split the reports or use CSV with run IDs."
        );
        run.finish()
    }
}

pub fn parse(text: &str, id: &str) -> Result<Run> {
    static UNIT_DATA: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b(?:const|var|let)\s+UNIT_DATA\s*=\s*").unwrap());
    if let Some(marker) = UNIT_DATA.find(text) {
        return cargo_html(&text[marker.end()..], text, id);
    }
    let plain = PATTERNS.color.replace_all(text, "");
    let mut log = Log::default();
    for (i, line) in plain.lines().enumerate() {
        let line = line.trim();
        if !line.is_empty() {
            log.line(line, id)
                .with_context(|| format!("Line {}", i + 1))?;
        }
    }
    log.finish()
}

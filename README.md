<p align="center"><img src="docs/images/banner.svg" width="100%" alt="Rusty Forge: Compare build times and identify slower steps"></p>
<h1 align="center"><img src="docs/images/icon.svg" width="40" height="40" align="middle" alt=""> Rusty Forge</h1>
<p align="center">
  <a href="https://github.com/rusty-win-tools/Forge/actions/workflows/windows.yml"><img src="https://github.com/rusty-win-tools/Forge/actions/workflows/windows.yml/badge.svg?branch=main" alt="Windows CI and release"></a>
  <a href="https://github.com/rusty-win-tools/Forge/actions/workflows/security.yml"><img src="https://github.com/rusty-win-tools/Forge/actions/workflows/security.yml/badge.svg?branch=main" alt="Repository security"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license"></a>
</p>
<p align="center"><a href="#windows-downloads">Install</a> &middot; <a href="#daily-workflow">Daily workflow</a> &middot; <a href="#local-data-and-limits">Data</a> &middot; <a href="#build-and-test">Build</a> &middot; <a href="https://github.com/rusty-win-tools/Forge/blob/main/docs/images/icon.ico?raw=true">Windows icon</a></p>

Compare captured build timings on Windows. Forge reads reports and logs, not projects. It does not invoke a compiler, run repository scripts, evaluate HTML or JavaScript, contact a service, or look up commits.

## Windows downloads

Choose the download that matches **Settings > System > About > System type**. No GitHub account is required.

| Your PC | Installer | Portable |
| --- | --- | --- |
| Intel or AMD (x64) | [Install x64](https://github.com/rusty-win-tools/Forge/releases/latest/download/Forge-windows-x64.msi) | [x64 ZIP](https://github.com/rusty-win-tools/Forge/releases/latest/download/Forge-windows-x64.zip) |
| Windows on Arm (ARM64) | [Install ARM64](https://github.com/rusty-win-tools/Forge/releases/latest/download/Forge-windows-arm64.msi) | [ARM64 ZIP](https://github.com/rusty-win-tools/Forge/releases/latest/download/Forge-windows-arm64.zip) |

- **Installer:** Close the app before updating. Run the MSI, then open **Rusty Forge** from Start. It installs for your account only. Uninstall in **Settings > Apps** without removing your data or portable copies.
- **Portable:** Extract the **entire ZIP** into a new folder and run `Forge.exe`. Keep `rusty-forge-engine.exe`, the runtime, resources and subfolders together.

Both formats contain the WinUI 3 app, its local Rust engine, .NET and the Windows App SDK.
`Forge.exe` alone is not a portable copy. To check the download in PowerShell, run
`Get-FileHash .\Forge-windows-x64.msi -Algorithm SHA256`, replacing the filename with your MSI or ZIP.
Compare the hash with the entry in [SHA256SUMS.txt](https://github.com/rusty-win-tools/Forge/releases/latest/download/SHA256SUMS.txt) from the same release.

Neither the original build tools nor an account are needed to analyze reports.

## Daily workflow

1. Drop files onto Forge, choose **Import files**, or use **Import** to paste timing text. Use one build per native log. CSV, JSON and exported histories may contain several runs.
2. Check the preview, give each run a unique ID and optionally enter a commit, branch or CI revision. Use the run selector to edit each item in a batch. File stems or report identifiers are suggestions. **Save** adds the whole batch; conflicts never replace old runs.
3. **History** plots overall time in import order, not commit date. Filter the chart and table by run ID, commit or tool. Select a point or a row for the current build. Choose a baseline from the other selector; **Swap** reverses direction. Missing data leaves gaps. Use **Steps** to inspect duration, call count and first start, then select a step to trace just that measurement across runs.
4. **Compare** shows overall and per-step deltas. Adjust both regression thresholds, show only regressions or switch between impact and input order. Hover a row for the full name and values. The units selector changes the display, not the underlying measurements.
5. Export all runs as re-importable JSON before pruning. **Remove current** requires confirmation and only changes local history. Existing export files are never overwritten.

| Shortcut | Action |
| --- | --- |
| Ctrl+O | Open timing files |
| Ctrl+I | Open the paste/import page |
| Ctrl+F / Esc | Focus / clear a visible filter |
| Ctrl+S | Export all saved runs |
| Ctrl+B | Toggle the sidebar; theme control is at the bottom |

## Try a comparison without running a build

Paste this CSV into **Import**, press **Preview text**, then **Save all 2 runs**. Select `r42` as baseline and `r43` as current. Overall time changes from 1.80 s to 2.68 s (+880 ms). With the default gates the earliest regression is `resolve, deps` at 0 ms, not `compile`, which adds the most time.

```csv
run,commit,step,duration,unit,start,total_ms
r42,104ab3,compile,1.2,s,0.42,1800
r42,104ab3,"resolve, deps",200,ms,0,
r42,104ab3,check,0,ms,45,
r42,104ab3,retired,90,ms,1700,
r43,67d8cf,compile,2050,ms,490,2680
r43,67d8cf,"resolve, deps",350,ms,0,
r43,67d8cf,check,120,ms,120,
r43,67d8cf,link,95,ms,2550,
```

CSV and tab-separated input require `step` and `duration` (or `duration_ms` / `duration_s`). `run`, `commit`, `unit`, `start`, `total` and `calls` are optional. Repeat the run ID on every row. An explicit overall time may appear once or match across rows. Start is an offset from the build's beginning. Numeric values default to milliseconds; `_ms` and `_s` columns set an explicit default. Values with units such as `250us`, `1.3s`, `2m 5s`, `3h` or `00:00:02.15` also work. Use a decimal point, not thousands separators.

Structured JSON uses the same measurements. Supply a run object or wrap multiple objects in `{"runs":[...]}`. A step can override the run's unit:

```json
{
  "run": "nightly-18",
  "commit": "c25be6",
  "unit": "s",
  "total": 2.5,
  "steps": [
    {"name": "compile", "duration": 1.6, "start": 0.2},
    {"name": "link", "duration_ms": 420, "start_ms": 1910}
  ]
}
```

## Native report examples

These are inputs, not commands for Forge to run. Collect output from a trusted build that you already perform. Each example below can also be pasted separately.

### Rust / Cargo

Use `target\cargo-timings\cargo-timing.html` from `cargo build --timings` or the timestamped equivalent. Forge deserializes the JSON `UNIT_DATA` array and reads the reported total. Cargo unit durations and starts are seconds. It also accepts line-delimited Cargo `timing-info` events containing target names and durations. A plain `Finished … target(s) in …` line gives only a total; ordinary `Compiling` lines contain no durations.

```html
<table><tr><td>Total time:</td><td>3.5s</td></tr></table>
<script>
const UNIT_DATA = [
  {"i":0,"name":"canvas","version":"0.2.1","target":"","start":0.04,"duration":1.25},
  {"i":1,"name":"editor","version":"1.1.0","target":" editor \"bin\"","start":1.3,"duration":2.1}
];
</script>
```

### .NET / MSBuild

Use an English text console log with `-clp:PerformanceSummary` (disable the terminal logger with `--tl:off` on supporting .NET versions). Binary `.binlog` files are not parsed. Project evaluation, project, target and task groups remain separate. Project paths use the last component. Selected .NET terminal `succeeded (…s)` records and `Build succeeded in …s` totals also work.

```text
Target Performance Summary:
       16 ms  ResolveReferences                         1 calls
      841 ms  CoreCompile                               1 calls
Task Performance Summary:
        6 ms  Copy                                      4 calls
      827 ms  Csc                                       1 calls
Time Elapsed 00:00:01.51
```

### Node / npm

Choose the `*-timing.json` generated by npm's `--timing` option in its configured log directory. Timers are in milliseconds. The `npm` timer is overall; unfinished timers are ignored. Earlier `npm timing command:run Completed in 1323ms` and numbered debug lines also work. Forge recognizes typical Vite `✓ built in …`, webpack compile and esbuild completion lines.

```json
{
  "metadata": {"id":"npm-build-8", "version":"10.9.0"},
  "timers": {"npm:load":12, "command:run":1323, "npm":1384},
  "unfinishedTimers": {}
}
```

## Reading the numbers

- Forge stores milliseconds. **Reported** uses the tool's total; **last step end** is an estimate when all start offsets are available. Without either, CSV/JSON show a **step sum** (only suitable for sequential work). Nested npm and MSBuild timers or parallel Cargo units are never automatically summed into wall time. Missing totals are shown as `—`.
- Step names match exactly. Repeated names within a run combine durations and call counts and retain the earliest known start when every occurrence is timed. Cargo keys include the target suffix, not the crate version. Project file names, repeated versions and other identical labels can therefore combine; provide distinct structured names when needed.
- Change is current minus baseline. A shared step is a regression when it increases by **both** the relative gate (default 10%) and absolute gate (100 ms). Growth from zero uses the absolute gate and displays `from 0`. New or missing steps are not silently treated as zero. **Earliest** uses the smallest current start among regressions. Without starts, Forge shows the first listed regression, not a claim about execution order. Compare equivalent hardware, profiles and cache states.

## Local data and limits

History, selected IDs, thresholds, display settings, appearance and a session lock live in `%LOCALAPPDATA%\Rusty\Forge.WinUI`. Raw reports, HTML, npm commands and pasted text are not saved. Labels and timer names can contain paths or project details; check them before sharing an export. If `history.json` cannot be read, Forge blocks changes. Preserve the file before repairing or moving it aside and retrying.

Use UTF-8 or BOM-marked UTF-16 text. Limits: 16 files per batch, 32 MiB per file, 64 MiB per batch, 1 MiB pasted text, 20,000 step rows per run, 500 saved runs, 100,000 saved steps and 32 MiB of history. Use a performance summary instead of an oversized diagnostic log. Unsupported/localized log lines are skipped; check the preview. Invalid structured records, ambiguous mixed-tool logs and conflicting totals reject the import.

## App updates

**App updates > Check for updates** compares this copy with the latest stable release on GitHub.
Turn on **Check automatically** for daily checks while the app is open and an in-app notice for each new version.
Checks are optional and off by default. They request only this app's public release address, never upload
your files or install anything. Check preferences and results are saved locally.

## Worksets and offline guide

Open **Worksets** from the sidebar or press **Ctrl+Alt+J**. Search page names,
saved worksets and the built-in guide. Press Enter to open the first matching page.
Choose **Build**, add pages in the order you use them, rearrange the steps and
save a named workset. Reopen it under **Saved** and choose a step to go there.
Press **Ctrl+Alt+J** again to pick up at the next step. A step changes the view;
it never automatically runs a command. Up to 24 worksets are stored locally in
`worksets.txt` alongside appearance settings.

## WinUI 3 and local builds

The Windows downloads use WinUI 3 and a local Rust engine. Settings and
Worksets live in `%LOCALAPPDATA%\Rusty\Forge.WinUI`, separate from the classic app.

For a framework-dependent build, use the .NET 10 SDK, Windows App Runtime 2, stable Rust
for MSVC, Visual C++ tools and the Windows SDK:

```powershell
dotnet build .\winui\RustyForge.csproj -c Release -r win-x64 -p:Platform=x64
cargo test --locked --release --manifest-path .\winui\engine\Cargo.toml
```

Open `Forge.exe` in the build output. Keep `rusty-forge-engine.exe` and
the other output files beside it. Press **Ctrl+Alt+J** for Worksets and help.

For a self-contained build, run `.\release.ps1` from the repository root.
It checks the Rust engine, publishes the WinUI project and verifies the ZIP
under `dist`. The root Cargo project also contains the classic interface.
GitHub Actions builds x64 and ARM64, checks the installers against the ZIPs,
and publishes both formats and checksums only for the PR merge at the tip of `main`.

## Build and test

Use stable Rust for Windows MSVC, Visual Studio C++ Build Tools and a Windows SDK with the resource compiler. Forge uses the vendored `pulse_ui` (eframe/egui), `rfd`, `csv`, `regex`, `serde` and `serde_json`.

```powershell
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
.\release.ps1
```

Tests exercise realistic Cargo HTML/events, UTF-16 MSBuild summaries, npm JSON/debug lines, Node tool output, structured timing records, regression ordering, history persistence and safe export with isolated local fixtures.

### Build the Windows installer

From the repository root in PowerShell 7.3 or later, with the .NET 10 SDK:

```powershell
.\release.ps1 -Architecture x64
.\installer\build.ps1 -Architecture x64
```

Use `arm64` in both commands for Windows on Arm. The installer script restores WiX 5.0.2
in a temporary folder and checks every installed file against the ZIP before writing
the MSI to `dist`.

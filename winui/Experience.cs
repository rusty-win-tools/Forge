using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Shapes;
using Windows.System;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private sealed record BuildInfo(string Id, string Commit, string Source, int Steps, string Total, string Basis);
    private sealed record History(BuildInfo[] Runs, string Current, string Baseline, string[] Units, string Unit,
        double Percent, double MinMs, string? Warning);
    private sealed record Totals(string Before, string Now, string Delta);
    private sealed record Point(string Id, double? Ms, string Label);
    private sealed record Timeline(Totals Totals, Point[] Series, string[] Axis);
    private sealed record Step(string Name, string Time, string Start, uint Calls, double Ms);
    private sealed record Measurements(BuildInfo Run, int Count, Step[] Rows, double Peak);
    private sealed record Change(string Name, string Before, string Now, string Delta, string Percent, string Status, string Start);
    private sealed record Diff(Totals Totals, int Regressions, string? First, string? FirstStep, bool Mixed, int Count, Change[] Rows);

    private const int HistoryPage = 0, ComparePage = 1, StepsPage = 2, ImportPage = 3;
    private static readonly JsonSerializerOptions ForgeJson = new(JsonSerializerDefaults.Web);
    private readonly ScrollViewer[] pages = [new(), new(), new(), new()];
    private readonly string[] queries = ["", "", "", ""];
    private readonly int[] offsets = new int[4];
    private History? history;
    private int currentPage, renderVersion;
    private string? metric;
    private string backupName = "Forge history";
    private bool onlyRegressions, busy, previewLongest;
    private bool impact = true, longest = true;
    private double? draftPercent, draftMs;
    private TextBox? currentFilter;

    private void BuildPages()
    {
        ReceivePathsAsync = ReviewReportsAsync;
        InstallTimingDrop();
        CanClosePreviewAsync = async () =>
        {
            if (busy) { Notify("Wait for the current operation to finish."); return false; }
            return (review == null && paste.Length == 0 && draftPercent == null && draftMs == null)
                || await ConfirmAsync("Discard unsaved changes?",
                    "Pending runs, pasted timing text and unapplied thresholds will be discarded. Saved history will not change.", "Discard");
        };
        var add = ActionButton("Import timings", () => NavigateAsync(ImportPage), true);
        var reload = ActionButton("Reload", () => ChangeAsync(new { op = "reload" }));
        AddPage("History", "\uE9D2", pages[HistoryPage], () => RenderAsync(HistoryPage), Strip(reload, add));
        AddPage("Compare", "\uE8AB", pages[ComparePage], () => RenderAsync(ComparePage));
        AddPage("Steps", "\uE8FD", pages[StepsPage], () => RenderAsync(StepsPage));
        AddPage("Import", "\uE8B5", pages[ImportPage], () => RenderAsync(ImportPage));
        AddAccelerator(VirtualKey.I, VirtualKeyModifiers.Control, () => GoTo(ImportPage));
        AddAccelerator(VirtualKey.O, VirtualKeyModifiers.Control, async () => await GuardAsync(ChooseFilesAsync));
        AddAccelerator(VirtualKey.S, VirtualKeyModifiers.Control, async () => await GuardAsync(BackupAsync));
        AddAccelerator(VirtualKey.F, VirtualKeyModifiers.Control, () =>
        {
            if (!busy && currentFilter?.IsLoaded == true)
            {
                currentFilter.Focus(FocusState.Keyboard);
                currentFilter.SelectAll();
            }
        });
    }

    private Task NavigateAsync(int page) { GoTo(page); return Task.CompletedTask; }

    private async Task<T> ReadReportAsync<T>(object request) where T : class =>
        (await CallAsync(request)).Deserialize<T>(ForgeJson) ?? throw new InvalidDataException("No report was returned.");

    private async Task WithWriteAsync(Func<Task> work)
    {
        if (busy) return;
        busy = true;
        foreach (var page in pages) page.IsEnabled = false;
        try { await work(); }
        finally
        {
            busy = false;
            foreach (var page in pages) page.IsEnabled = true;
        }
    }

    private Task ChangeAsync(object request, bool appliedGates = false) => WithWriteAsync(async () =>
    {
        history = await ReadReportAsync<History>(request);
        if (appliedGates) draftPercent = draftMs = null;
        offsets[ComparePage] = offsets[StepsPage] = 0;
        await RenderAsync(currentPage);
        if (history.Warning != null) Notify(history.Warning, InfoBarSeverity.Warning);
    });

    private async Task RenderAsync(int page)
    {
        int version = ++renderVersion;
        currentPage = page;
        currentFilter = null;
        var viewport = pages[page];
        viewport.Content = Caption("Reading local timings…");
        try
        {
            history ??= await ReadReportAsync<History>(new { op = "state" });
            var state = history;
            if (version != renderVersion) return;
            var body = new StackPanel { Spacing = 12, Padding = new(0, 0, 10, 12) };
            if (page == ImportPage) await ShowImportAsync(body);
            else if (state.Runs.Length == 0 || (page == ComparePage && state.Runs.Length < 2))
            {
                body.Children.Add(Card(new StackPanel { Spacing = 12, Children =
                {
                    Heading(state.Runs.Length == 0 ? "Where did the build slow down?" : "Add a second build to compare"),
                    Note("Import captured Cargo timings, MSBuild performance summaries, npm timers or structured CSV, TSV and JSON. Forge never runs builds or executes a report."),
                    Strip(ActionButton("Choose reports…", ChooseFilesAsync, true), ActionButton("Paste timings", () => NavigateAsync(ImportPage)))
                }}));
                body.Children.Add(ImportGuide());
            }
            else
            {
                body.Children.Add(PairBar(state));
                switch (page)
                {
                    case HistoryPage: await ShowHistoryAsync(body, state); break;
                    case ComparePage: await ShowComparisonAsync(body, state); break;
                    case StepsPage: await ShowStepsAsync(body, false); break;
                }
            }
            if (version == renderVersion) viewport.Content = body;
        }
        catch (PreviewException error)
        {
            if (version != renderVersion) return;
            viewport.Content = Card(new StackPanel { Spacing = 12, Children =
            {
                Heading("Could not load the report"), Note(error.Message),
                ActionButton("Retry", () => RenderAsync(page))
            }});
        }
    }

    private static TextBlock Note(string text)
    {
        var note = Caption(text);
        note.TextWrapping = TextWrapping.Wrap;
        return note;
    }

    private static StackPanel Strip(params FrameworkElement[] children)
    {
        var line = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
        foreach (var child in children) line.Children.Add(child);
        return line;
    }

    private static Grid Columns(params (double Width, FrameworkElement Child)[] columns)
    {
        var grid = new Grid { ColumnSpacing = 12 };
        foreach (var (width, item) in columns)
        {
            Grid.SetColumn(item, grid.ColumnDefinitions.Count);
            grid.ColumnDefinitions.Add(new() { Width = width == 0 ? GridLength.Auto : new GridLength(width, GridUnitType.Star) });
            grid.Children.Add(item);
        }
        return grid;
    }

    private static ComboBox Options(string label, string[] values, string selected)
    {
        var box = new ComboBox { Header = label, ItemsSource = values, SelectedItem = selected, HorizontalAlignment = HorizontalAlignment.Stretch };
        AutomationProperties.SetName(box, label);
        return box;
    }

    private Task SelectAsync(string id, bool baseline = false) => ChangeAsync(new { op = "select", id, baseline });

    private Grid PairBar(History state)
    {
        string[] ids = state.Runs.Select(r => r.Id).Reverse().ToArray();
        var baseline = Options("Baseline", ids, state.Baseline);
        var current = Options("Current", ids, state.Current);
        var swap = ActionButton("Swap", () => SelectAsync(state.Baseline));
        swap.VerticalAlignment = VerticalAlignment.Bottom;
        baseline.IsEnabled = swap.IsEnabled = ids.Length > 1;
        var units = Options("Units", state.Units, state.Unit);
        units.Width = 96;
        baseline.SelectionChanged += async (_, _) =>
        {
            if (baseline.SelectedItem is string id && id != state.Baseline) await GuardAsync(() => SelectAsync(id, true));
        };
        current.SelectionChanged += async (_, _) =>
        {
            if (current.SelectedItem is string id && id != state.Current) await GuardAsync(() => SelectAsync(id));
        };
        units.SelectionChanged += async (_, _) =>
        {
            if (units.SelectedItem is string unit && unit != state.Unit)
                await GuardAsync(() => ChangeAsync(new { op = "settings", unit, percent = state.Percent, minMs = state.MinMs }));
        };
        return Columns((1, baseline), (0, swap), (1, current), (0, units));
    }

    private static Grid TotalCards(Totals totals)
    {
        static Border Metric(string label, string value) => Card(new StackPanel { Spacing = 4, Children = { Caption(label), Heading(value) } });
        return Columns((1, Metric("Baseline", totals.Before)), (1, Metric("Current", totals.Now)), (1.4, Metric("Change", totals.Delta)));
    }

    private Grid Search<T>(int page, string hint, Func<Task<T>> read, Action<T> show)
    {
        var search = new TextBox { Text = queries[page], PlaceholderText = hint, MaxLength = 250, IsSpellCheckEnabled = false };
        int version = renderVersion, revision = 0;
        search.Loaded += (_, _) => { if (version == renderVersion) currentFilter = search; };
        AutomationProperties.SetName(search, hint);
        async Task Apply(bool delay)
        {
            if (version != renderVersion) return;
            int request = ++revision;
            offsets[page] = 0;
            queries[page] = search.Text;
            if (delay) await Task.Delay(240);
            if (version != renderVersion || request != revision || hostClosing) return;
            var result = await read();
            if (version == renderVersion && request == revision && !hostClosing) show(result);
        }
        search.TextChanging += async (_, _) => await GuardAsync(() => Apply(true));
        search.KeyDown += async (_, e) =>
        {
            if (e.Key != VirtualKey.Enter && e.Key != VirtualKey.Escape) return;
            if (e.Key == VirtualKey.Escape) search.Text = "";
            e.Handled = true;
            await GuardAsync(() => Apply(false));
        };
        return Row(new FontIcon { Glyph = "\uE721", FontSize = 15 }, search, ActionButton("Apply filter", () => Apply(false)));
    }

    private ListView Table(string name, string[] headers, double[] widths,
        IEnumerable<(string Key, string[] Values)> rows, Func<string, Task> choose,
        IReadOnlyDictionary<string, double>? shares = null)
    {
        Grid Cells(string[] values, bool header)
        {
            var cells = Columns(values.Select((v, index) => (widths[index], (FrameworkElement)(header ? Caption(v) : new TextBlock
            {
                Text = string.IsNullOrWhiteSpace(v) ? "—" : v, TextTrimming = TextTrimming.CharacterEllipsis
            }))).ToArray());
            cells.Margin = header ? new(10, 4, 10, 6) : new(0, 6, 0, 6);
            ToolTipService.SetToolTip(cells, string.Join("\n", headers.Zip(values, (h, v) => $"{h}: {v}")));
            AutomationProperties.SetName(cells, string.Join(", ", values));
            return cells;
        }
        var list = new ListView { SelectionMode = ListViewSelectionMode.None, IsItemClickEnabled = true, Header = Cells(headers, true), MaxHeight = 320 };
        AutomationProperties.SetName(list, name);
        foreach (var (key, values) in rows)
        {
            var row = Cells(values, false);
            row.Tag = key;
            if (shares != null && shares.TryGetValue(key, out double share))
            {
                var bar = new ProgressBar
                {
                    Maximum = 1, Value = share, IsHitTestVisible = false,
                    VerticalAlignment = VerticalAlignment.Bottom, Margin = new(0, 0, 0, -5)
                };
                Grid.SetColumnSpan(bar, widths.Length);
                AutomationProperties.SetName(bar, "Duration relative to the longest matching step");
                row.Children.Add(bar);
            }
            list.Items.Add(row);
        }
        list.ItemClick += async (_, e) =>
        {
            if (e.ClickedItem is FrameworkElement { Tag: string key })
                await GuardAsync(() => choose(key));
        };
        return list;
    }

    private Grid Pager(int page, int rows, int count)
    {
        int offset = offsets[page];
        Button Move(string text, int to, bool allowed)
        {
            var button = ActionButton(text, () => { offsets[page] = to; return RenderAsync(page); });
            button.IsEnabled = allowed;
            return button;
        }
        var range = Caption(count == 0 ? "Nothing matches this filter." : $"{offset + 1:N0}–{offset + rows:N0} of {count:N0}");
        range.VerticalAlignment = VerticalAlignment.Center;
        return Row(Move("Previous", Math.Max(0, offset - 64), offset > 0), range, Move("Next", offset + rows, offset + rows < count));
    }

    private async Task ShowHistoryAsync(StackPanel panel, History state)
    {
        Task<Timeline> Read() => ReadReportAsync<Timeline>(new { op = "trend", step = metric, query = queries[HistoryPage] });
        var trend = await Read();
        panel.Children.Add(TotalCards(trend.Totals));
        var chart = new StackPanel { Spacing = 6 };
        var title = Label(metric ?? "Overall build time");
        ToolTipService.SetToolTip(title, title.Text);
        if (metric == null) chart.Children.Add(title);
        else chart.Children.Add(Row(Caption("Step"), title, ActionButton("All build totals", () => { metric = null; return RenderAsync(HistoryPage); })));
        var plot = new ContentControl { HorizontalContentAlignment = HorizontalAlignment.Stretch };
        chart.Children.Add(plot);
        if (metric == null && state.Runs.Any(run => run.Basis != "reported"))
            chart.Children.Add(Note("Some overall durations are estimated or missing. Check each run’s timing basis before comparing."));
        chart.Children.Add(Note("Oldest to newest import. The ring marks the baseline and the large dot marks the current run. Choose a point or row to change the current run. Missing measurements leave gaps."));
        panel.Children.Add(Card(chart));
        var results = new StackPanel { Spacing = 8 };
        var runs = state.Runs.ToDictionary(r => r.Id);
        void Show(Timeline data)
        {
            plot.Content = Chart(data, state, runs);
            results.Children.Clear();
            if (data.Series.Length == 0)
            {
                results.Children.Add(Note("No runs match this filter."));
                return;
            }
            int offset = offsets[HistoryPage] = Math.Min(offsets[HistoryPage], (data.Series.Length - 1) / 64 * 64);
            var visible = data.Series.Reverse().Skip(offset).Take(64).ToArray();
            results.Children.Add(Table("Build history", ["Run", "Revision", "Tool", "Steps", "Overall", "Basis", "Role"], [2, 1.4, 1.2, .7, 1, 1.4, 1],
            visible.Select(p =>
            {
                var run = runs[p.Id];
                return (p.Id, new[] { p.Id, run.Commit, run.Source, run.Steps.ToString("N0"), run.Total, run.Basis,
                    p.Id == state.Current ? "Current" : p.Id == state.Baseline ? "Baseline" : "" });
            }), id => SelectAsync(id)));
            if (data.Series.Length > 64) results.Children.Add(Pager(HistoryPage, visible.Length, data.Series.Length));
        }
        panel.Children.Add(Search(HistoryPage, "Filter by run ID, commit or tool", Read, Show));
        panel.Children.Add(results);
        Show(trend);
        panel.Children.Add(Strip(ActionButton("Current steps", () => NavigateAsync(StepsPage)),
            ActionButton("Compare runs", () => NavigateAsync(ComparePage)), ActionButton("Remove current…", async () =>
            {
                if (!await ConfirmAsync($"Remove {state.Current}?", "This deletes the selected timing record from preview history only. Export a backup first if needed.", "Remove")) return;
                metric = null;
                await ChangeAsync(new { op = "remove", id = state.Current, confirmed = true });
            })));
        var name = new TextBox { Text = backupName, MaxLength = 100 };
        AutomationProperties.SetName(name, "New history export name");
        name.TextChanging += (_, _) => backupName = name.Text;
        var export = ActionButton("Export all in…", BackupAsync);
        panel.Children.Add(Row(Caption("Backup name"), name, Strip(Caption(".json"), export)));
    }

    private Task BackupAsync() => WithWriteAsync(async () =>
    {
        if (history is not { Runs.Length: > 0 }) throw new InvalidOperationException("Save a reviewed build before exporting history.");
        string stem = backupName.Trim();
        if (stem.Length == 0 || stem.IndexOfAny(System.IO.Path.GetInvalidFileNameChars()) >= 0) throw new ArgumentException("Choose a valid backup name in History.");
        if (currentPage != HistoryPage && !await ConfirmAsync("Export saved history?",
            $"Create {stem}.json with every saved run? Uncommitted timings are not included.", "Choose folder")) return;
        if (await OpenFolderAsync() is not string folder) return;
        string path = System.IO.Path.Combine(folder, stem + ".json");
        int count = (await CallAsync(new { op = "export", path })).GetInt32();
        Notify($"Exported {count:N0} runs to {path}", InfoBarSeverity.Success);
    });

    private FrameworkElement Chart(Timeline trend, History state, IReadOnlyDictionary<string, BuildInfo> runs)
    {
        Point[] points = trend.Series;
        if (!points.Any(p => p.Ms != null)) return Note("No recorded time for this selection.");
        double peak = points.Max(p => p.Ms ?? 0);
        var axis = new Canvas { Height = 116, Width = 98, VerticalAlignment = VerticalAlignment.Top };
        for (int i = 0; i < trend.Axis.Length; i++)
        {
            if (peak == 0 && i != 2) continue;
            var label = Caption(trend.Axis[i]);
            label.Width = axis.Width;
            label.TextAlignment = TextAlignment.Right;
            ToolTipService.SetToolTip(label, trend.Axis[i]);
            Canvas.SetTop(label, 4 + 45 * i);
            axis.Children.Add(label);
        }
        var canvas = new Canvas { Height = 116, MinWidth = Math.Max(300, points.Length * 24) };
        var ink = (Brush)Application.Current.Resources["PreviewAccent"];
        canvas.SizeChanged += (_, _) =>
        {
            canvas.Children.Clear();
            for (int y = 13; y <= 103; y += 45)
                canvas.Children.Add(new Line { X2 = canvas.ActualWidth, Y1 = y, Y2 = y, Stroke = ink, Opacity = .25, IsHitTestVisible = false });
            (double X, double Y)? prior = null;
            for (int i = 0; i < points.Length; i++)
            {
                Point point = points[i];
                if (point.Ms == null) { prior = null; continue; }
                double x = points.Length == 1 ? canvas.ActualWidth / 2 : 12 + Math.Max(0, canvas.ActualWidth - 24) * i / (points.Length - 1);
                double y = peak == 0 ? 103 : 103 - 90 * point.Ms.Value / peak;
                if (prior is { } previous)
                    canvas.Children.Add(new Line { X1 = previous.X, Y1 = previous.Y, X2 = x, Y2 = y, Stroke = ink, StrokeThickness = 2, IsHitTestVisible = false });
                prior = (x, y);
                bool baseline = point.Id == state.Baseline;
                double diameter = point.Id == state.Current ? 14 : baseline ? 12 : 8;
                var button = new Button
                {
                    Style = StyleFor("SubtleButtonStyle"), Width = 22, Height = 22, Padding = new(0),
                    Content = new Ellipse { Width = diameter, Height = diameter, Fill = baseline ? null : ink, Stroke = ink, StrokeThickness = 2 }
                };
                var run = runs[point.Id];
                string role = point.Id == state.Current ? "Current" : baseline ? "Baseline" : "Run";
                string caption = $"{role}: {point.Id}  ·  {point.Label}\n{run.Source}  ·  {run.Basis}" +
                    (run.Commit.Length == 0 ? "" : $"\n{run.Commit}");
                ToolTipService.SetToolTip(button, caption);
                AutomationProperties.SetName(button, caption);
                button.Click += async (_, _) => await GuardAsync(() => SelectAsync(point.Id));
                Canvas.SetLeft(button, x - 11);
                Canvas.SetTop(button, y - 11);
                canvas.Children.Add(button);
            }
        };
        var scroll = new ScrollViewer { Content = canvas, HorizontalScrollMode = ScrollMode.Enabled, HorizontalScrollBarVisibility = ScrollBarVisibility.Auto, VerticalScrollMode = ScrollMode.Disabled };
        scroll.Loaded += (_, _) =>
        {
            int index = Array.FindIndex(points, p => p.Id == state.Current);
            if (index >= 0 && points.Length > 1 && scroll.ScrollableWidth > 0)
            {
                double x = 12 + (canvas.ActualWidth - 24) * index / (points.Length - 1);
                scroll.ChangeView(Math.Clamp(x - scroll.ViewportWidth / 2, 0, scroll.ScrollableWidth), null, null, true);
            }
        };
        return Columns((0, axis), (1, scroll));
    }

    private async Task ShowComparisonAsync(StackPanel panel, History state)
    {
        Task<Diff> Read() => ReadReportAsync<Diff>(new { op = "compare", impact, regressions = onlyRegressions, offset = offsets[ComparePage], query = queries[ComparePage] });
        var diff = await Read();
        panel.Children.Add(TotalCards(diff.Totals));
        var percent = new NumberBox { Header = "Increase (%)", Value = draftPercent ?? state.Percent, Minimum = 0, Maximum = 10000 };
        var absolute = new NumberBox { Header = "Increase (ms)", Value = draftMs ?? state.MinMs, Minimum = 0, Maximum = 86400000 };
        percent.ValueChanged += (_, _) => draftPercent = percent.Value == state.Percent ? null : percent.Value;
        absolute.ValueChanged += (_, _) => draftMs = absolute.Value == state.MinMs ? null : absolute.Value;
        var apply = ActionButton("Apply both gates", () =>
        {
            if (!double.IsFinite(percent.Value) || !double.IsFinite(absolute.Value)) throw new ArgumentException("Enter both regression thresholds.");
            return ChangeAsync(new { op = "settings", unit = state.Unit, percent = percent.Value, minMs = absolute.Value }, appliedGates: true);
        }, true);
        var reset = ActionButton("Reset", () => ChangeAsync(new { op = "resetGates" }, appliedGates: true));
        apply.VerticalAlignment = reset.VerticalAlignment = VerticalAlignment.Bottom;
        panel.Children.Add(Columns((1, percent), (1, absolute), (0, apply), (0, reset)));
        var before = state.Runs.First(run => run.Id == state.Baseline);
        var now = state.Runs.First(run => run.Id == state.Current);
        var summary = new StackPanel { Spacing = 6, Children =
        {
            Heading($"{diff.Regressions:N0} step regressions  ·  ≥ {state.Percent:G}% and ≥ {state.MinMs:G} ms"),
            Note($"{before.Id}: {before.Source} ({before.Basis})  →  {now.Id}: {now.Source} ({now.Basis})"),
            Note(diff.First ?? "No shared step reached both thresholds.")
        }};
        if (diff.Mixed) summary.Children.Add(new InfoBar
        {
            IsOpen = true, IsClosable = false, Severity = InfoBarSeverity.Warning,
            Message = "The tool or timing basis differs. Check whether the totals are comparable."
        });
        if (diff.FirstStep is string first) summary.Children.Add(ActionButton("Trace first regression", () => TraceAsync(first)));
        panel.Children.Add(Card(summary));
        var results = new StackPanel { Spacing = 8 };
        void Show(Diff data)
        {
            results.Children.Clear();
            results.Children.Add(Table("Step changes", ["Step", "Baseline", "Current", "Change", "Relative", "Result", "Start"], [2.2,1,1,1,1,1.3,1],
                data.Rows.Select(row => (row.Name, new[] { row.Name, row.Before, row.Now, row.Delta, row.Percent, row.Status, row.Start })), TraceAsync));
            results.Children.Add(Pager(ComparePage, data.Rows.Length, data.Count));
        }
        panel.Children.Add(Search(ComparePage, "Filter step names", Read, Show));
        var regressions = new CheckBox { Content = "Regressions only", IsChecked = onlyRegressions };
        var sort = new CheckBox { Content = "Largest impact first", IsChecked = impact };
        async Task Refresh()
        {
            onlyRegressions = regressions.IsChecked == true;
            impact = sort.IsChecked == true;
            offsets[ComparePage] = 0;
            await RenderAsync(ComparePage);
        }
        regressions.Click += async (_, _) => await GuardAsync(Refresh);
        sort.Click += async (_, _) => await GuardAsync(Refresh);
        panel.Children.Add(Strip(regressions, sort));
        panel.Children.Add(results);
        Show(diff);
        panel.Children.Add(Note("Select a step to trace its history. Names match exactly. Repeated steps are summed; added and missing steps are not treated as zero."));
    }

    private Task TraceAsync(string step)
    {
        metric = step;
        queries[HistoryPage] = "";
        offsets[HistoryPage] = 0;
        return NavigateAsync(HistoryPage);
    }

    private async Task ShowStepsAsync(StackPanel panel, bool preview)
    {
        int page = preview ? ImportPage : StepsPage;
        Task<Measurements> Read() => ReadReportAsync<Measurements>(new
        {
            op = "steps", preview = preview ? (int?)reviewIndex : null, revision = review?.Revision,
            longest = preview ? previewLongest : longest, query = queries[page], offset = offsets[page]
        });
        var steps = await Read();
        var info = steps.Run;
        panel.Children.Add(Note($"{info.Source}  ·  {info.Total} ({info.Basis})  ·  {info.Steps:N0} steps"));
        if (!preview && info.Commit.Length != 0) panel.Children.Add(Note($"Revision: {info.Commit}"));
        if (info.Steps == 0) { panel.Children.Add(Note("Only an overall duration was reported.")); return; }
        panel.Children.Add(Note(info.Basis switch
        {
            "step sum" => "No reported total. The step sum assumes sequential work. Include total_ms when work overlaps.",
            "last step end" => "The estimated total ends with the last timed step and excludes unreported work after it.",
            "no overall time" => "No overall time was reported. Nested and parallel timers are not summed.",
            _ => "Overlapping timers need not add up to wall time. Listing order is not necessarily execution order."
        }));
        var results = new StackPanel { Spacing = 8 };
        void Show(Measurements data)
        {
            var shares = data.Peak > 0 ? data.Rows.ToDictionary(row => row.Name, row => row.Ms / data.Peak) : null;
            var table = Table("Recorded steps", ["Step", "Duration", "First start", "Calls"], [4,1.4,1.4,1],
                data.Rows.Select(row => (row.Name, new[] { row.Name, row.Time, row.Start, row.Calls.ToString("N0") })), TraceAsync, shares);
            table.IsItemClickEnabled = !preview;
            results.Children.Clear();
            results.Children.Add(table);
            results.Children.Add(Pager(page, data.Rows.Length, data.Count));
            if (shares != null) results.Children.Add(Note("Bar lengths compare each duration to the longest matching step across all pages."));
        }
        panel.Children.Add(Search(page, "Filter step names", Read, Show));
        var sort = new CheckBox { Content = "Longest first", IsChecked = preview ? previewLongest : longest };
        sort.Click += async (_, _) => await GuardAsync(async () =>
        {
            if (preview) previewLongest = sort.IsChecked == true;
            else longest = sort.IsChecked == true;
            offsets[page] = 0;
            await RenderAsync(page);
        });
        panel.Children.Add(sort);
        panel.Children.Add(results);
        Show(steps);
        if (!preview) panel.Children.Add(Note("Select a step to trace its timing across builds."));
    }
}

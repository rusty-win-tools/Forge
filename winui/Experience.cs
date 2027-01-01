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
    private sealed record TimingColumn(string Title, double Weight, bool Numeric = false, int CompactUnder = -1);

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
        AddPage("History", "\uE9D2", pages[HistoryPage], () => RenderAsync(HistoryPage), RustyUi.Toolbar(reload, add));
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
                body.Children.Add(state.Runs.Length == 0
                    ? RustyUi.Empty("\uE9D2", "No saved timings yet", "Choose or drop a timing report, or paste captured output. Forge reads the data locally without running the build.")
                    : RustyUi.Empty("\uE8AB", "Add a second build to compare", $"Only {state.Current} is saved. Import another run to compare overall and per-step timings."));
                body.Children.Add(RustyUi.Toolbar(ActionButton("Choose reports…", ChooseFilesAsync, true),
                    ActionButton("Paste timings", () => NavigateAsync(ImportPage))));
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
        note.VerticalAlignment = VerticalAlignment.Center;
        return note;
    }

    private static Grid WithAction(FrameworkElement field, FrameworkElement action)
    {
        var grid = RustyUi.Cells((field, 1), (action, 1));
        grid.ColumnDefinitions[1].Width = GridLength.Auto;
        return grid;
    }

    private void FitToPage(int page, Control control, double fraction, double minimum, double maximum)
    {
        var viewport = pages[page];
        void Resize()
        {
            double height = Math.Clamp(viewport.ActualHeight * fraction, minimum, maximum);
            if (control is ListView) control.MaxHeight = height;
            else control.Height = height;
        }
        void Fit(object sender, SizeChangedEventArgs args) => Resize();
        control.Loaded += (_, _) => { viewport.SizeChanged += Fit; Resize(); };
        control.Unloaded += (_, _) => viewport.SizeChanged -= Fit;
        Resize();
    }

    private static ComboBox Options(string label, string[] values, string selected)
    {
        var box = new ComboBox { Header = label, ItemsSource = values, SelectedItem = selected, HorizontalAlignment = HorizontalAlignment.Stretch };
        AutomationProperties.SetName(box, label);
        ToolTipService.SetToolTip(box, selected);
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
        ToolTipService.SetToolTip(swap, "Swap the baseline and current run");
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
        var currentRun = WithAction(current, units);
        return ids.Length == 1 ? currentRun : RustyUi.Pair(WithAction(baseline, swap), currentRun, 610);
    }

    private static Grid TotalCards(History state, Totals totals, bool step = false)
    {
        var current = state.Runs.First(run => run.Id == state.Current);
        if (state.Runs.Length == 1)
            return RustyUi.Pair(RustyUi.Metric(step ? "Step duration" : "Build duration", totals.Now),
                RustyUi.Metric("Recorded steps", $"{current.Steps:N0}", $"{current.Source}  ·  {current.Basis}"), 430);
        var baseline = state.Runs.First(run => run.Id == state.Baseline);
        string[] change = totals.Delta.Split('·', 2, StringSplitOptions.TrimEntries);
        string Source(BuildInfo run) => step ? run.Source : $"{run.Source}  ·  {run.Basis}";
        return RustyUi.Tiles(new FrameworkElement[]
        {
            RustyUi.Metric("Baseline duration", totals.Before, Source(baseline)),
            RustyUi.Metric("Current duration", totals.Now, Source(current)),
            RustyUi.Metric(step ? "Step change" : "Overall change", change[0], change.ElementAtOrDefault(1))
        }, 205, 3);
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

    private FrameworkElement Table(int page, string name, TimingColumn[] columns,
        IEnumerable<(string Key, string[] Values)> rows, Func<string, Task>? choose,
        IReadOnlyDictionary<string, double>? shares = null)
    {
        var lines = new List<Grid>();
        Grid Line(string[] values, string? key = null)
        {
            bool header = key == null;
            var fields = new (FrameworkElement Element, double Weight)[columns.Length];
            for (int i = 0; i < columns.Length; i++)
            {
                var column = columns[i];
                var value = string.IsNullOrWhiteSpace(values[i]) ? "—" : values[i];
                var cell = RustyUi.Cell(value, column.Numeric, header || column.Title is "Revision" or "Basis" || value == "—");
                if (!header && (column.Title == "Role" && value == "Current" || column.Title == "Result" && value == "Regression"))
                    cell.FontWeight = Microsoft.UI.Text.FontWeights.SemiBold;
                FrameworkElement field = cell;
                if (i == 0 && key != null && shares != null && shares.TryGetValue(key, out double share))
                {
                    var bar = new ProgressBar { Maximum = 1, Value = share, IsHitTestVisible = false, Height = 4 };
                    AutomationProperties.SetName(bar, "Duration relative to the longest matching step");
                    field = new StackPanel { Spacing = 4, Children = { cell, bar } };
                }
                fields[i] = (field, column.Weight);
            }
            var row = RustyUi.Cells(fields);
            row.Tag = key;
            row.RowDefinitions.Add(new() { Height = GridLength.Auto });
            row.RowDefinitions.Add(new() { Height = GridLength.Auto });
            if (!header)
            {
                string description = string.Join("\n", columns.Zip(values, (c, v) => $"{c.Title}: {v}"));
                ToolTipService.SetToolTip(row, description);
                AutomationProperties.SetName(row, description);
            }
            lines.Add(row);
            return row;
        }
        var header = RustyUi.Inset(Line(columns.Select(c => c.Title).ToArray()));
        header.Padding = new(12, 6, 14, 6);
        var list = new ListView
        {
            SelectionMode = ListViewSelectionMode.None, IsItemClickEnabled = choose != null,
            ItemContainerStyle = StyleFor("ResultItem")
        };
        FitToPage(page, list, page == HistoryPage ? .5 : .68, 235, 760);
        AutomationProperties.SetName(list, name);
        foreach (var (key, values) in rows) list.Items.Add(Line(values, key));
        list.ItemClick += async (_, e) =>
        {
            if (choose != null && e.ClickedItem is FrameworkElement { Tag: string key })
                await GuardAsync(() => choose(key));
        };
        var table = new StackPanel { Spacing = 3, Children = { header, list } };
        var paired = columns.Select(c => c.CompactUnder).Where(i => i >= 0).ToHashSet();
        bool compact = false;
        void Fit(double width)
        {
            bool stack = width < (columns.Length > 4 ? 850 : 520);
            if (compact == stack || paired.Count == 0) return;
            compact = stack;
            foreach (var row in lines)
            {
                row.RowSpacing = compact ? 3 : 0;
                row.ColumnSpacing = compact ? 8 : 12;
                for (int i = 0; i < columns.Length; i++)
                {
                    bool second = compact && columns[i].CompactUnder >= 0;
                    var cell = (FrameworkElement)row.Children[i];
                    Grid.SetColumn(cell, second ? columns[i].CompactUnder : i);
                    Grid.SetRow(cell, second ? 1 : 0);
                    Grid.SetRowSpan(cell, compact && !second && !paired.Contains(i) ? 2 : 1);
                    row.ColumnDefinitions[i].Width = second ? new GridLength(0) : new GridLength(columns[i].Weight, GridUnitType.Star);
                }
            }
        }
        table.SizeChanged += (_, e) => Fit(e.NewSize.Width);
        Fit(pages[page].ActualWidth);
        return table;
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
        range.HorizontalAlignment = HorizontalAlignment.Center;
        return Row(Move("Previous", Math.Max(0, offset - 64), offset > 0), range, Move("Next", offset + rows, offset + rows < count));
    }

    private async Task ShowHistoryAsync(StackPanel panel, History state)
    {
        Task<Timeline> Read() => ReadReportAsync<Timeline>(new { op = "trend", step = metric, query = queries[HistoryPage] });
        var trend = await Read();
        panel.Children.Add(TotalCards(state, trend.Totals, metric != null));
        var chart = new StackPanel { Spacing = 8 };
        var title = Heading(metric ?? "Overall build time");
        title.TextWrapping = TextWrapping.Wrap;
        ToolTipService.SetToolTip(title, title.Text);
        if (metric == null) chart.Children.Add(title);
        else chart.Children.Add(Row(RustyUi.Badge("Step"), title, ActionButton("All build totals", () => { metric = null; return RenderAsync(HistoryPage); })));
        var plot = new ContentControl { HorizontalContentAlignment = HorizontalAlignment.Stretch };
        chart.Children.Add(plot);
        chart.Children.Add(Note("Oldest to newest import  ·  Ring: baseline  ·  Large dot: current  ·  Gaps: no measurement. Select a point or row to change the current run."));
        if (metric == null && state.Runs.Any(run => run.Basis != "reported"))
            chart.Children.Add(Note("Some overall durations are estimated or missing. Check each run’s timing basis before comparing."));
        var chartCard = Card(chart);
        panel.Children.Add(chartCard);
        var results = new StackPanel { Spacing = 8 };
        var runs = state.Runs.ToDictionary(r => r.Id);
        void Show(Timeline data)
        {
            results.Children.Clear();
            chartCard.Visibility = ShowIf(data.Series.Length > 0 || metric != null);
            if (data.Series.Length == 0)
            {
                plot.Content = null;
                results.Children.Add(RustyUi.Empty("\uE721", "No matching runs", "Try another run ID, commit or tool, or press Esc in the filter to clear it."));
                return;
            }
            plot.Content = Chart(data, state, runs);
            int offset = offsets[HistoryPage] = Math.Min(offsets[HistoryPage], (data.Series.Length - 1) / 64 * 64);
            var visible = data.Series.Reverse().Skip(offset).Take(64).ToArray();
            results.Children.Add(Table(HistoryPage, "Build history",
            [
                new("Run", 2), new("Revision", 1.4, CompactUnder: 0), new("Tool", 1.2), new("Steps", .72, true),
                new("Overall", 1.3, true), new("Basis", 1.4, CompactUnder: 2), new("Role", 1)
            ],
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
        panel.Children.Add(RustyUi.Toolbar(ActionButton("Current steps", () => NavigateAsync(StepsPage)),
            ActionButton("Compare runs", () => NavigateAsync(ComparePage)), ActionButton("Remove current…", async () =>
            {
                if (!await ConfirmAsync($"Remove {state.Current}?", "This deletes the selected timing record from saved history only. Export a backup first if needed.", "Remove")) return;
                metric = null;
                await ChangeAsync(new { op = "remove", id = state.Current, confirmed = true });
            })));
        var name = new TextBox { Text = backupName, MaxLength = 100 };
        AutomationProperties.SetName(name, "New history export name");
        name.TextChanging += (_, _) => backupName = name.Text;
        var export = ActionButton("Export all in…", BackupAsync);
        var backup = Row(Note("Backup name"), name, Note(".json"));
        panel.Children.Add(RustyUi.Pair(backup, export, 510, 2.6));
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
        if (!points.Any(p => p.Ms != null)) return RustyUi.Inset(Note("No recorded time for this selection. Missing measurements are not counted as zero."));
        const double height = 152, inset = 16, span = height - 2 * inset;
        double peak = points.Max(p => p.Ms ?? 0);
        var axis = new Canvas { Height = height, Width = Math.Clamp(trend.Axis.Max(s => s.Length) * 7.5, 68, 144), VerticalAlignment = VerticalAlignment.Top };
        for (int i = 0; i < trend.Axis.Length; i++)
        {
            if (peak == 0 && i != 2) continue;
            var label = RustyUi.Cell(trend.Axis[i], numeric: true, muted: true);
            label.Width = axis.Width;
            Canvas.SetTop(label, inset - 8 + span * i / 2);
            axis.Children.Add(label);
        }
        var canvas = new Canvas { Height = height, MinWidth = Math.Max(200, points.Length * 28d) };
        double X(int index) => points.Length == 1 ? canvas.ActualWidth / 2
            : inset + Math.Max(0, canvas.ActualWidth - 2 * inset) * index / (points.Length - 1);
        void Draw()
        {
            if (canvas.ActualWidth <= 0) return;
            var ink = TrendInk(canvas);
            canvas.Children.Clear();
            for (double y = inset; y <= inset + span; y += span / 2)
                canvas.Children.Add(new Line { X2 = canvas.ActualWidth, Y1 = y, Y2 = y, Stroke = ink, Opacity = .25, IsHitTestVisible = false });
            (double X, double Y)? prior = null;
            for (int i = 0; i < points.Length; i++)
            {
                Point point = points[i];
                if (point.Ms == null) { prior = null; continue; }
                double x = X(i);
                double y = inset + span - (peak == 0 ? 0 : span * point.Ms.Value / peak);
                if (prior is { } previous)
                    canvas.Children.Add(new Line { X1 = previous.X, Y1 = previous.Y, X2 = x, Y2 = y, Stroke = ink, StrokeThickness = 2, IsHitTestVisible = false });
                prior = (x, y);
                bool baseline = point.Id == state.Baseline;
                double diameter = point.Id == state.Current ? 14 : baseline ? 12 : 8;
                var button = new Button
                {
                    Style = StyleFor("SubtleButtonStyle"), Width = 26, Height = 26, Padding = new(0),
                    Content = new Ellipse { Width = diameter, Height = diameter, Fill = baseline ? null : ink, Stroke = ink, StrokeThickness = 2 }
                };
                var run = runs[point.Id];
                string role = point.Id == state.Current ? "Current" : baseline ? "Baseline" : "Run";
                string caption = $"{role}: {point.Id}  ·  {point.Label}\n{run.Source}  ·  {run.Basis}" +
                    (run.Commit.Length == 0 ? "" : $"\n{run.Commit}");
                ToolTipService.SetToolTip(button, caption);
                AutomationProperties.SetName(button, caption);
                button.Click += async (_, _) => await GuardAsync(() => SelectAsync(point.Id));
                Canvas.SetLeft(button, x - 13);
                Canvas.SetTop(button, y - 13);
                Canvas.SetZIndex(button, 1);
                canvas.Children.Add(button);
            }
        }
        canvas.SizeChanged += (_, _) => Draw();
        canvas.ActualThemeChanged += (_, _) => Draw();
        var scroll = new ScrollViewer
        {
            Content = canvas, HorizontalScrollMode = ScrollMode.Enabled, HorizontalScrollBarVisibility = ScrollBarVisibility.Auto,
            VerticalScrollMode = ScrollMode.Disabled, VerticalScrollBarVisibility = ScrollBarVisibility.Disabled
        };
        AutomationProperties.SetName(scroll, "Imported timings, oldest to newest");
        scroll.SizeChanged += (_, e) => canvas.Width = Math.Max(canvas.MinWidth, e.NewSize.Width);
        scroll.Loaded += (_, _) =>
        {
            int index = Array.FindIndex(points, p => p.Id == state.Current);
            if (index >= 0 && points.Length > 1 && scroll.ScrollableWidth > 0)
                scroll.ChangeView(Math.Clamp(X(index) - scroll.ViewportWidth / 2, 0, scroll.ScrollableWidth), null, null, true);
        };
        var chart = RustyUi.Cells((axis, 1), (scroll, 1));
        chart.ColumnDefinitions[0].Width = GridLength.Auto;
        return chart;
    }

    private static Brush TrendInk(FrameworkElement plot)
    {
        string theme = new Windows.UI.ViewManagement.AccessibilitySettings().HighContrast ? "HighContrast"
            : plot.ActualTheme == ElementTheme.Light ? "Light" : "Default";
        foreach (var resources in Application.Current.Resources.MergedDictionaries)
            if (resources.ThemeDictionaries.TryGetValue(theme, out var dictionary) && dictionary is ResourceDictionary colors &&
                colors.TryGetValue("PreviewAccent", out var accent) && accent is Brush brush) return brush;
        return (Brush)Application.Current.Resources["PreviewAccent"];
    }

    private async Task ShowComparisonAsync(StackPanel panel, History state)
    {
        Task<Diff> Read() => ReadReportAsync<Diff>(new { op = "compare", impact, regressions = onlyRegressions, offset = offsets[ComparePage], query = queries[ComparePage] });
        var diff = await Read();
        panel.Children.Add(TotalCards(state, diff.Totals));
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
        var gates = new StackPanel { Spacing = 8, Children =
        {
            Heading("Regression thresholds"),
            RustyUi.Tiles(new FrameworkElement[] { percent, absolute }, 134, 2),
            RustyUi.Toolbar(apply, reset)
        }};
        var summary = new StackPanel { Spacing = 8, Children =
        {
            Heading(diff.Regressions == 1 ? "1 step regression" : $"{diff.Regressions:N0} step regressions"),
            Note($"Applied gates: increase ≥ {state.Percent:G}% and ≥ {state.MinMs:G} ms"),
            Note(diff.First ?? "No shared step reached both thresholds.")
        }};
        if (diff.FirstStep is string first) summary.Children.Add(ActionButton("Trace first regression", () => TraceAsync(first)));
        panel.Children.Add(RustyUi.Pair(Card(summary), Card(gates), 715, 1.12));
        if (diff.Mixed) panel.Children.Add(new InfoBar
        {
            IsOpen = true, IsClosable = false, Severity = InfoBarSeverity.Warning,
            Message = "The tool or timing basis differs. Check whether the totals are comparable."
        });
        var results = new StackPanel { Spacing = 8 };
        void Show(Diff data)
        {
            results.Children.Clear();
            if (data.Count == 0)
            {
                results.Children.Add(RustyUi.Empty("\uE721", "No matching steps",
                    onlyRegressions ? "Clear Regressions only or change the filter to see other changes." :
                    queries[ComparePage].Length > 0 ? "Edit the search or press Esc in the filter to clear it." : "Neither run contains individual step timings."));
                return;
            }
            results.Children.Add(Table(ComparePage, "Step changes",
            [
                new("Step", 2.2), new("Baseline", 1.15, true), new("Current", 1.15, true), new("Change", 1.2, true),
                new("Relative", 1, true, 3), new("Result", 1.32, CompactUnder: 0), new("Start", 1.12, true)
            ],
                data.Rows.Select(row => (row.Name, new[] { row.Name, row.Before, row.Now, row.Delta, row.Percent, row.Status, row.Start })), TraceAsync));
            if (data.Count > 64) results.Children.Add(Pager(ComparePage, data.Rows.Length, data.Count));
        }
        var regressions = new CheckBox { Content = "Regressions only", IsChecked = onlyRegressions, MinWidth = 0 };
        var sort = new CheckBox { Content = "Largest impact first", IsChecked = impact, MinWidth = 0 };
        async Task Refresh()
        {
            onlyRegressions = regressions.IsChecked == true;
            impact = sort.IsChecked == true;
            offsets[ComparePage] = 0;
            await RenderAsync(ComparePage);
        }
        regressions.Click += async (_, _) => await GuardAsync(Refresh);
        sort.Click += async (_, _) => await GuardAsync(Refresh);
        panel.Children.Add(RustyUi.Pair(Search(ComparePage, "Filter step names", Read, Show),
            RustyUi.Toolbar(regressions, sort), 680, 1.2));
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
        var revision = Note(!preview && info.Commit.Length != 0 ? $"{info.Basis}  ·  Revision: {info.Commit}" : info.Basis);
        revision.IsTextSelectionEnabled = true;
        panel.Children.Add(Row(RustyUi.Badge(info.Source), revision, RustyUi.Cell($"{info.Total}  ·  {info.Steps:N0} steps", numeric: true)));
        if (info.Steps == 0)
        {
            panel.Children.Add(RustyUi.Empty("\uE8FD", "No individual steps", "Only an overall duration was reported. Import a report with step names and durations for a breakdown."));
            return;
        }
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
            results.Children.Clear();
            if (data.Count == 0)
            {
                results.Children.Add(RustyUi.Empty("\uE721", "No matching steps", "Try another name or press Esc in the filter to clear it."));
                return;
            }
            var shares = data.Peak > 0 ? data.Rows.ToDictionary(row => row.Name, row => row.Ms / data.Peak) : null;
            var table = Table(page, "Recorded steps",
                [new("Step", 4), new("Duration", 1.5, true), new("First start", 1.5, true, 1), new("Calls", .95, true)],
                data.Rows.Select(row => (row.Name, new[] { row.Name, row.Time, row.Start, row.Calls.ToString("N0") })),
                preview ? null : TraceAsync, shares);
            results.Children.Add(table);
            if (data.Count > 64) results.Children.Add(Pager(page, data.Rows.Length, data.Count));
            if (shares != null) results.Children.Add(Note("Bar lengths compare each duration to the longest matching step across all pages."));
        }
        var sort = new CheckBox { Content = "Longest first", IsChecked = preview ? previewLongest : longest };
        sort.Click += async (_, _) => await GuardAsync(async () =>
        {
            if (preview) previewLongest = sort.IsChecked == true;
            else longest = sort.IsChecked == true;
            offsets[page] = 0;
            await RenderAsync(page);
        });
        panel.Children.Add(RustyUi.Pair(Search(page, "Filter step names", Read, Show), sort, 515, 2.8));
        panel.Children.Add(results);
        Show(steps);
        if (!preview) panel.Children.Add(Note("Select a step to trace its timing across builds."));
    }
}

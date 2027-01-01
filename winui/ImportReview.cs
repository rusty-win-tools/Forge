using System.Text;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Windows.ApplicationModel.DataTransfer;
using Windows.Storage.Pickers;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private sealed record Batch(long Revision, string[] Origins, BuildInfo[] Runs);
    private sealed class Edit(BuildInfo run)
    {
        internal string Id { get; set; } = run.Id;
        internal string Commit { get; set; } = run.Commit;
    }

    private Batch? review;
    private Edit[] edits = [];
    private int reviewIndex;
    private string paste = "";
    private StackPanel? pasteWorkspace;
    private bool pastedBatch;

    private void InstallTimingDrop()
    {
        Root.AllowDrop = true;
        Root.DragOver += (_, args) =>
        {
            if (!args.DataView.Contains(StandardDataFormats.StorageItems)) return;
            args.AcceptedOperation = busy || hostDialog ? DataPackageOperation.None : DataPackageOperation.Copy;
            args.Handled = true;
        };
        Root.Drop += async (_, args) =>
        {
            if (!args.DataView.Contains(StandardDataFormats.StorageItems)) return;
            args.Handled = true;
            if (busy || hostDialog) return;
            string[]? paths = null;
            var deferral = args.GetDeferral();
            try
            {
                await GuardAsync(async () =>
                {
                    var items = await args.DataView.GetStorageItemsAsync();
                    if (items.Count is < 1 or > 16) throw new ArgumentException("Drop 1–16 timing reports.");
                    paths = items.Select(item => item.Path).ToArray();
                });
            }
            finally { deferral.Complete(); }
            if (paths != null) await GuardAsync(() => ReviewReportsAsync(paths));
        };
    }

    private Task ReviewReportsAsync(string[] paths)
    {
        if (busy) throw new InvalidOperationException("Wait for the current operation to finish.");
        if (review != null) throw new InvalidOperationException("Save or discard the pending batch in Import before opening new reports.");
        return PreviewAsync(new { op = "preview", paths }, fromPaste: false);
    }

    private async Task ChooseFilesAsync()
    {
        if (busy) return;
        if (review != null) { GoTo(ImportPage); return; }
        var picker = new FileOpenPicker();
        WinRT.Interop.InitializeWithWindow.Initialize(picker, Hwnd);
        foreach (string ext in new[] { ".log", ".txt", ".html", ".htm", ".json", ".jsonl", ".csv", ".tsv" })
            picker.FileTypeFilter.Add(ext);
        var reports = await picker.PickMultipleFilesAsync();
        if (reports.Count == 0) return;
        await ReviewReportsAsync(reports.Select(file => file.Path).ToArray());
    }

    private Task PreviewAsync(object request, bool fromPaste) => WithWriteAsync(async () =>
    {
        Notify("Reading timing records locally. Nothing is being executed or saved.");
        review = await ReadReportAsync<Batch>(request);
        pastedBatch = fromPaste;
        edits = review.Runs.Select(run => new Edit(run)).ToArray();
        queries[ImportPage] = "";
        previewLongest = false;
        reviewIndex = offsets[ImportPage] = 0;
        GoTo(ImportPage);
    });

    private static Expander ImportGuide() => new()
    {
        Header = "Supported timing reports", HorizontalAlignment = HorizontalAlignment.Stretch,
        HorizontalContentAlignment = HorizontalAlignment.Stretch,
        Content = new StackPanel { Spacing = 8, Children =
        {
            Note("Cargo  ·  cargo-timing.html or captured Finished lines. A Finished line reports only the total."),
            Note("MSBuild  ·  PerformanceSummary text and Time Elapsed. Binary logs are not supported."),
            Note("Node / npm  ·  npm timing JSON or completion lines, Vite, webpack and esbuild summaries."),
            Note("CSV, TSV and JSON  ·  Include a step and duration. Add start times and an overall total when work overlaps."),
            new TextBlock { Text = "run,commit,step,duration_ms,start_ms,total_ms", TextWrapping = TextWrapping.Wrap,
                IsTextSelectionEnabled = true, FontFamily = new FontFamily("Cascadia Mono, Consolas") }
        }}
    };

    private async Task ShowImportAsync(StackPanel panel)
    {
        if (review is not Batch batch)
        {
            if (pasteWorkspace != null)
            {
                if (pasteWorkspace.Parent is Panel prior) prior.Children.Remove(pasteWorkspace);
                panel.Children.Add(pasteWorkspace);
                return;
            }
            pasteWorkspace = new StackPanel { Spacing = 12 };
            panel.Children.Add(pasteWorkspace);
            panel = pasteWorkspace;
            var text = new TextBox
            {
                PlaceholderText = "Paste a timing report, or CSV with step and duration_ms columns…",
                AcceptsReturn = true, Text = paste, TextWrapping = TextWrapping.Wrap,
                IsTextPredictionEnabled = false, IsSpellCheckEnabled = false,
                FontFamily = new FontFamily("Cascadia Mono, Consolas")
            };
            FitToPage(ImportPage, text, .5, 225, 690);
            AutomationProperties.SetName(text, "Pasted timing input");
            var size = RustyUi.Cell("", numeric: true, muted: true);
            void Update() => size.Text = $"{Encoding.UTF8.GetByteCount(paste):N0} UTF-8 bytes / 1 MiB";
            text.BeforeTextChanging += (_, args) =>
            {
                if (Encoding.UTF8.GetByteCount(args.NewText) <= 1024 * 1024 && !args.NewText.Contains('\0')) return;
                args.Cancel = true;
                Notify("Edit cancelled. Paste up to 1 MiB of UTF-8 timing text without NUL bytes.", InfoBarSeverity.Warning);
            };
            text.TextChanging += (_, _) => { paste = text.Text; Update(); };
            Update();
            var preview = ActionButton("Preview text", () => PreviewAsync(new { op = "preview", text = paste }, fromPaste: true), true);
            var clear = ActionButton("Clear", async () =>
            {
                if (paste.Length != 0 && await ConfirmAsync("Discard pasted text?", "This also clears the editor undo history.", "Discard"))
                {
                    paste = "";
                    pasteWorkspace = null;
                    await RenderAsync(ImportPage);
                }
            });
            var files = new StackPanel { Spacing = 12, Children =
            {
                Card(new StackPanel { Spacing = 10, Children =
                {
                    Heading("Captured build reports"),
                    Note("Choose or drop up to 16 UTF-8 or BOM-marked UTF-16 reports. Forge reads timings without evaluating HTML or running tools."),
                    RustyUi.Cells((RustyUi.Cell("Per file", muted: true), 1), (RustyUi.Cell("32 MiB", numeric: true), 1)),
                    RustyUi.Cells((RustyUi.Cell("Per batch", muted: true), 1), (RustyUi.Cell("64 MiB", numeric: true), 1)),
                    ActionButton("Choose files…", ChooseFilesAsync)
                }}),
                ImportGuide()
            }};
            var editor = Card(new StackPanel { Spacing = 10, Children =
            {
                Row(Heading("Paste timings"), size, new Grid()),
                Note("Paste Cargo, MSBuild or npm timings, JSON, CSV or TSV. Only reviewed runs are saved. Raw input stays in memory."),
                text, RustyUi.Toolbar(preview, clear)
            }});
            panel.Children.Add(RustyUi.Pair(files, editor, 735, .7));
            return;
        }
        var choose = new ComboBox
        {
            Header = "Run to review", HorizontalAlignment = HorizontalAlignment.Stretch,
            ItemsSource = edits.Select((run, i) => $"{i + 1}. {run.Id}").ToArray(), SelectedIndex = reviewIndex
        };
        choose.SelectionChanged += async (_, _) =>
        {
            if (choose.SelectedIndex < 0 || choose.SelectedIndex == reviewIndex) return;
            reviewIndex = choose.SelectedIndex;
            queries[ImportPage] = "";
            offsets[ImportPage] = 0;
            await GuardAsync(() => RenderAsync(ImportPage));
        };
        var label = edits[reviewIndex];
        var id = new TextBox { Header = "Unique run ID", Text = label.Id, MaxLength = 160, IsSpellCheckEnabled = false };
        var revision = new TextBox { Header = "Revision (optional)", PlaceholderText = "Commit, branch or CI revision",
            Text = label.Commit, MaxLength = 160, IsSpellCheckEnabled = false };
        AutomationProperties.SetName(revision, "Commit, branch or CI revision (optional)");
        var origin = RustyUi.Cell(batch.Origins[reviewIndex], muted: true);
        origin.IsTextSelectionEnabled = true;
        panel.Children.Add(Row(Heading("Review timings"), origin, RustyUi.Badge($"{reviewIndex + 1:N0} of {batch.Runs.Length:N0}")));
        panel.Children.Add(RustyUi.Pair(choose, RustyUi.Pair(id, revision, 465, .85), 760, .54));
        var save = ActionButton(batch.Runs.Length == 1 ? "Save run" : $"Save all {batch.Runs.Length:N0} runs", () => SaveBatchAsync(batch), true);
        var warning = new InfoBar { IsClosable = false, Severity = InfoBarSeverity.Warning };
        int request = 0;
        int version = renderVersion;
        async Task ValidateAsync(bool delay)
        {
            int sequence = ++request;
            save.IsEnabled = false;
            if (delay) await Task.Delay(220);
            if (version != renderVersion || sequence != request || review != batch || hostClosing) return;
            var result = await CallAsync(new { op = "labels", revision = batch.Revision, labels = RunLabels() });
            if (version != renderVersion || sequence != request || review != batch) return;
            save.IsEnabled = result.GetProperty("valid").GetBoolean();
            warning.Message = save.IsEnabled ? "" : result.GetProperty("message").GetString();
            warning.IsOpen = !save.IsEnabled;
        }
        id.TextChanging += async (_, _) => { label.Id = id.Text; await GuardAsync(() => ValidateAsync(true)); };
        revision.TextChanging += async (_, _) => { label.Commit = revision.Text; await GuardAsync(() => ValidateAsync(true)); };
        panel.Children.Add(warning);
        panel.Children.Add(RustyUi.Toolbar(save,
            ActionButton("Discard batch", async () =>
            {
                if (!await ConfirmAsync("Discard the pending batch?", "This removes the preview and edited labels, not the original reports.", "Discard")) return;
                await WithWriteAsync(async () =>
                {
                    await CallAsync(new { op = "discard", revision = batch.Revision });
                    review = null;
                    pastedBatch = false;
                    edits = [];
                    await RenderAsync(ImportPage);
                });
            })));
        panel.Children.Add(Note("All runs are saved together. Filters affect only this preview. Duplicate IDs never replace history."));
        if (paste.Length != 0 && !pastedBatch) panel.Children.Add(Note("Your separate pasted draft will still be available in Import."));
        await ValidateAsync(false);
        if (version != renderVersion || review != batch) return;
        await ShowStepsAsync(panel, true);
    }

    private object[] RunLabels() => edits.Select(edit => new { id = edit.Id, commit = edit.Commit }).ToArray();

    private Task SaveBatchAsync(Batch batch) => WithWriteAsync(async () =>
    {
        history = await ReadReportAsync<History>(new
        {
            op = "save", revision = batch.Revision, labels = RunLabels()
        });
        if (pastedBatch)
        {
            paste = "";
            pasteWorkspace = null;
        }
        pastedBatch = false;
        review = null;
        edits = [];
        metric = null;
        Array.Clear(offsets);
        Array.Fill(queries, "");
        GoTo(HistoryPage);
        Notify(history.Warning ?? (batch.Runs.Length == 1 ? "Added one run to history." : $"Added {batch.Runs.Length:N0} runs to history."),
            history.Warning == null ? InfoBarSeverity.Success : InfoBarSeverity.Warning);
    });
}

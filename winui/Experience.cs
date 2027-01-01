using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using System.Text.Json;
using Windows.ApplicationModel.DataTransfer;
using Windows.System;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private sealed record Criteria(string Query = "", string? Kind = null, string? Source = null,
        int Days = 0, string? Day = null, string? Group = null, string Mode = "signature");
    private Criteria _criteria = new();
    private bool _loaded, _working, _partial;
    private int _version, _inspection;
    private string _origin = "";
    private readonly Dictionary<int, TextBox> _search = [];

    private static StackPanel Stack(params UIElement[] controls)
    {
        var panel = new StackPanel { Spacing = 10 };
        foreach (var c in controls) panel.Children.Add(c);
        return panel;
    }

    private static TextBlock Note(string text)
    {
        var note = Caption(text);
        note.TextWrapping = TextWrapping.Wrap;
        note.TextTrimming = TextTrimming.None;
        note.IsTextSelectionEnabled = true;
        return note;
    }

    private static TextBlock TitleText(string text)
    {
        var title = Heading(text);
        title.TextWrapping = TextWrapping.Wrap;
        title.TextTrimming = TextTrimming.None;
        title.IsTextSelectionEnabled = true;
        return title;
    }

    private static Grid Fact(string label, string value)
    {
        var field = RustyUi.Cell(value, true);
        field.TextWrapping = TextWrapping.Wrap;
        field.TextTrimming = TextTrimming.None;
        field.IsTextSelectionEnabled = true;
        return RustyUi.Cells((Note(label), 1), (field, 1.85));
    }

    private Button RecordAction(string label, FrameworkElement content, Func<Task> action)
    {
        var button = ActionButton(label, action);
        button.Style = StyleFor("SubtleButtonStyle");
        button.HorizontalAlignment = button.HorizontalContentAlignment = HorizontalAlignment.Stretch;
        button.Padding = new Thickness(8, 7, 8, 7);
        button.Content = content;
        AutomationProperties.SetName(button, label);
        return button;
    }

    private static TextBlock Body(string text) => new() { Text = text, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true };

    private static ComboBox Choose(string label, params string[] values) => new()
    {
        Header = label, ItemsSource = values, SelectedIndex = 0, HorizontalAlignment = HorizontalAlignment.Stretch
    };

    private async Task Exclusive(Func<Task> work)
    {
        if (_working) { Notify("Wait for the current report operation to finish."); return; }
        _working = true;
        try { await work(); }
        finally { _working = false; }
    }

    private void BuildPages()
    {
        var command = RustyUi.Toolbar();
        var progress = new ProgressBar { IsIndeterminate = true, Visibility = Visibility.Collapsed };
        var status = Note("");
        bool unsaved = false, stopping = false;
        var cancel = ActionButton("Cancel scan", async () =>
        {
            if (stopping) return;
            stopping = true;
            status.Text = "Stopping the history scan…";
            await CallAsync(new { op = "cancel" });
        });
        cancel.Visibility = Visibility.Collapsed;
        var scan = Stack(status, progress, cancel);
        scan.Visibility = Visibility.Collapsed;
        var save = ActionButton("Export report…", () => Exclusive(Export));
        save.Visibility = Visibility.Collapsed;
        command.Children.Add(ActionButton("Scan this PC", () => Exclusive(() => Read(true)), true));
        command.Children.Add(ActionButton("Open…", () => Exclusive(() => Read(false))));
        command.Children.Add(save);
        Task<bool> Discard() => ConfirmAsync("Discard scanned crash records?",
            "This PC’s scan is only in memory. Export the report first to keep it.", "Discard");
        CanClosePreviewAsync = async () =>
        {
            if (_working) Notify(cancel.Visibility == Visibility.Visible
                ? "Cancel on Trends or wait for the scan to finish." : "Wait for the read or export to finish before closing.");
            return !_working && (!unsaved || await Discard());
        };
        ReceivePathsAsync = inputs => _working
            ? throw new InvalidOperationException("Wait for the current report operation.")
            : Exclusive(() => Read(false, inputs));
        async Task Read(bool local, string[]? inputs = null)
        {
            if (!local && inputs is null)
            {
                if (await OpenFileAsync(".json") is not string path) return;
                inputs = [path];
            }
            if (unsaved && !await Discard()) return;
            int current = hostIndex;
            if (local) GoTo(0);
            scan.Visibility = progress.Visibility = Visibility.Visible;
            status.Text = local ? "Reading Application, System, reliability history and local WER metadata…" : "Validating Crash report…";
            command.Visibility = Visibility.Collapsed;
            try
            {
                var data = await CallAsync(new { op = local ? "scan" : "open", inputs });
                while (data.TryGetProperty("phase", out var phase))
                {
                    cancel.Visibility = Visibility.Visible;
                    if (!stopping) status.Text = phase.ToString();
                    await Task.Delay(250);
                    data = await CallAsync(new { op = "progress" });
                }
                if (data.TryGetProperty("cancelled", out _))
                {
                    Notify("Scan cancelled. The previous report is unchanged.");
                    return;
                }
                unsaved = local;
                _version++;
                _loaded = true;
                _criteria = new();
                _origin = $"{(local ? "This PC" : Path.GetFileName(inputs?.FirstOrDefault()))}   •   Captured {data.GetProperty("captured")} UTC   •   {data.GetProperty("total")} records";
                _partial = data.GetProperty("partial").GetBoolean();
                if (_partial) _origin += "   •   Partial coverage";
                save.Visibility = Visibility.Visible;
                GoTo(data.GetProperty("total").GetInt32() == 0 ? 4 : current is 1 or 2 ? current : 0);
            }
            finally
            {
                scan.Visibility = progress.Visibility = cancel.Visibility = Visibility.Collapsed;
                stopping = false;
                status.Text = "";
                command.Visibility = Visibility.Visible;
            }
        }
        async Task Export()
        {
            if (!_loaded) { Notify("Scan or open a Crash report first."); return; }
            string? folder = await OpenFolderAsync();
            if (folder is null) return;
            string path = Path.Combine(folder, $"Crash-report-{DateTime.Now:yyyyMMdd-HHmmss}.json");
            if (!await ConfirmAsync("Export the complete report?",
                $"This includes all records, not just matches. Messages, names, IDs, paths and source errors may be sensitive. No dump header is included.\n\nNew file: {path}", "Save new file")) return;
            await CallAsync(new { op = "export", path, confirmed = true });
            unsaved = false;
            Notify($"Saved {path}", InfoBarSeverity.Success);
        }
        AddResults("Trends", "\uE9D2", "trends", command, scan);
        AddResults("Timeline", "\uE81C", "timeline", command);
        AddResults("Repeats", "\uE8FD", "repeats", command);
        AddDump(command);
        AddSources(command);
        AddAccelerator(VirtualKey.F5, VirtualKeyModifiers.None, async () => await GuardAsync(() => Exclusive(() => Read(true))));
        AddAccelerator(VirtualKey.O, VirtualKeyModifiers.Control, async () => await GuardAsync(() => Exclusive(() => Read(false))));
        AddAccelerator(VirtualKey.E, VirtualKeyModifiers.Control, async () => await GuardAsync(() => Exclusive(Export)));
        AddAccelerator(VirtualKey.F, VirtualKeyModifiers.Control, () =>
        {
            if (!_loaded) { Notify("Scan or open a report first."); return; }
            if (!_search.ContainsKey(hostIndex)) GoTo(1);
            var box = _search[hostIndex];
            box.Focus(FocusState.Keyboard);
            box.SelectAll();
        });
        Root.AllowDrop = true;
        Root.DragOver += (_, args) =>
        {
            if (!_working && args.DataView.Contains(StandardDataFormats.StorageItems))
                args.AcceptedOperation = DataPackageOperation.Copy;
        };
        Root.Drop += async (_, args) =>
        {
            if (!args.DataView.Contains(StandardDataFormats.StorageItems)) return;
            var deferral = args.GetDeferral();
            try
            {
                await GuardAsync(async () =>
                {
                    var items = await args.DataView.GetStorageItemsAsync();
                    await Exclusive(() => Read(false, items.Select(item => item.Path).ToArray()));
                });
            }
            finally { deferral.Complete(); }
        };
    }

    private Task Timeline(Criteria filter)
    {
        if (!_loaded) { Notify("Scan or open a Crash report to search its timeline."); return Task.CompletedTask; }
        _criteria = filter;
        GoTo(1);
        return Task.CompletedTask;
    }

    private void AddResults(string title, string glyph, string op,
        UIElement? commands = null, FrameworkElement? progress = null)
    {
        string[] kinds = ["All types", "App crash", "Hang", "Blue screen", "Unexpected stop", "Other WER", "Reliability history"];
        string[] sources = ["All sources", "Application", "System", "Reliability", "User WER", "Machine WER"];
        int[] spans = [0, 7, 30, 90];
        string[] modes = ["signature", "module", "code"];
        var query = new TextBox { Header = "Search records", PlaceholderText = "App, code, date or details" };
        _search[_search.Count] = query;
        var kind = Choose("Type", kinds);
        var source = Choose("Source", sources);
        var range = Choose("Through capture", "All dates", "Last 7 days", "Last 30 days", "Last 90 days");
        var grouping = Choose("Group by", "App + module + code", "Module", "Code");
        grouping.Visibility = ShowIf(op == "repeats");
        grouping.Header = null;
        grouping.MinWidth = 198;
        AutomationProperties.SetName(grouping, "Group by");
        var info = Note("");
        var count = Note("");
        var body = new Border();
        var previous = IconButton("\uE76B", "Previous page");
        var next = IconButton("\uE76C", "Next page");
        int offset = 0, version = 0;
        var reset = new Button { Content = "Reset" };
        var apply = new Button { Content = "Apply filters", Style = StyleFor("AccentButtonStyle") };
        var coverage = ActionButton("Review sources", () => { GoTo(4); return Task.CompletedTask; });
        var clearDay = new Button { Content = "Clear day" };
        var clearGroup = new Button { Content = "Clear group" };
        var groupKey = RustyUi.Cell("", muted: true);
        var scope = Row(RustyUi.Toolbar(clearDay, clearGroup), groupKey, new Grid());
        var fields = RustyUi.Tiles(new FrameworkElement[] { query, kind, source, range }, 180, 4);
        var filters = Card(Stack(Row(new Grid(), info, coverage), fields,
            Row(new Grid(), RustyUi.Toolbar(grouping, apply, reset), RustyUi.Toolbar(count, previous, next)), scope));
        var top = Stack();
        if (progress != null) top.Children.Add(progress);
        top.Children.Add(filters);
        var page = new ScrollViewer { Content = Stack(top, body) };
        ListView? list = null;
        ScrollViewer? detail = null;
        void Fit()
        {
            if (list == null || detail == null) return;
            double room = Math.Clamp(page.ActualHeight - top.ActualHeight - 12, 310, 960);
            list.MaxHeight = room - 66;
            detail.MaxHeight = body.ActualWidth >= 810 ? room : double.PositiveInfinity;
        }
        page.SizeChanged += (_, _) => Fit();
        top.SizeChanged += (_, _) => Fit();
        body.SizeChanged += (_, _) => Fit();
        async Task Load(int from)
        {
            int token = ++version, report = _version;
            filters.Visibility = ShowIf(_loaded);
            list = null;
            detail = null;
            body.Child = null;
            page.ChangeView(null, 0, null);
            if (!_loaded)
            {
                var intro = Stack(RustyUi.Empty(glyph, op switch
                {
                    "timeline" => "Inspect crash records in time order",
                    "repeats" => "Find recurring crashes and hangs",
                    _ => "Review crash history"
                }, "Scan Windows logs, reliability history and Report.wer metadata, or open or drop one local Crash JSON report up to 24 MiB."),
                    Note("Nothing is scanned on launch. Reports can reveal private names, paths and event messages. No repairs or uploads are performed."));
                if (op != "trends") intro.Children.Add(ActionButton("Go to Trends", () => { GoTo(0); return Task.CompletedTask; }));
                else intro.Children.Add(ActionButton("Review available sources", () => { GoTo(4); return Task.CompletedTask; }));
                body.Child = intro;
                return;
            }
            info.Text = _origin;
            coverage.Visibility = ShowIf(_partial);
            count.Text = "Filtering…";
            var f = _criteria;
            scope.Visibility = ShowIf(f.Day != null || f.Group != null);
            clearDay.Visibility = ShowIf(f.Day != null);
            clearDay.Content = $"Clear {f.Day}";
            clearGroup.Visibility = ShowIf(f.Group != null);
            groupKey.Text = f.Group ?? "";
            previous.IsEnabled = next.IsEnabled = false;
            var data = await CallAsync(new { op, query = f.Query, kind = f.Kind, source = f.Source,
                days = f.Days, day = f.Day, group = f.Group, mode = f.Mode, offset = from });
            if (version != token || _version != report) return;
            offset = from;
            int total = data.GetProperty("total").GetInt32();
            previous.Visibility = next.Visibility = ShowIf(op != "trends" && total > 100);
            previous.IsEnabled = offset > 0;
            next.IsEnabled = offset + 100 < total;
            string unit = op == "repeats" ? "groups" : "records";
            count.Text = total > 100 && op != "trends" ? $"{offset + 1:N0}–{Math.Min(total, offset + 100):N0} of {total:N0} {unit}" : $"{total:N0} {unit}";
            if (total == 0)
                body.Child = op == "repeats" ? RustyUi.Empty(glyph, "No repeated crashes, hangs or blue screens",
                    "Try another grouping or broaden your filters.") : RustyUi.Empty(glyph, "No matching records",
                    "Reset the filters or check Sources for missing or incomplete logs.");
            else if (op == "trends") body.Child = Trends(data);
            else
            {
                var results = ListResults(data, op == "repeats");
                list = results.List;
                detail = results.Detail;
                body.Child = results.Panes;
                Fit();
            }
        }
        void Sync()
        {
            query.Text = _criteria.Query;
            kind.SelectedIndex = Math.Max(0, Array.IndexOf(kinds, _criteria.Kind));
            source.SelectedIndex = Math.Max(0, Array.IndexOf(sources, _criteria.Source));
            range.SelectedIndex = Array.IndexOf(spans, _criteria.Days);
            grouping.SelectedIndex = Array.IndexOf(modes, _criteria.Mode);
        }
        async Task Apply()
        {
            string mode = modes[grouping.SelectedIndex];
            _criteria = _criteria with
            {
                Query = query.Text, Kind = kind.SelectedIndex > 0 ? kinds[kind.SelectedIndex] : null,
                Source = source.SelectedIndex > 0 ? sources[source.SelectedIndex] : null,
                Days = spans[range.SelectedIndex], Mode = mode, Group = mode == _criteria.Mode ? _criteria.Group : null
            };
            await Load(0);
        }
        async Task Reset() { _criteria = new(); Sync(); await Load(0); }
        clearDay.Click += async (_, _) => await GuardAsync(async () =>
        {
            _criteria = _criteria with { Day = null };
            await Load(0);
        });
        clearGroup.Click += async (_, _) => await GuardAsync(async () =>
        {
            _criteria = _criteria with { Group = null };
            await Load(0);
        });
        query.KeyDown += async (_, args) =>
        {
            if (args.Key is not (VirtualKey.Enter or VirtualKey.Escape)) return;
            args.Handled = true;
            await GuardAsync(args.Key == VirtualKey.Enter ? Apply : Reset);
        };
        apply.Click += async (_, _) => await GuardAsync(Apply);
        reset.Click += async (_, _) => await GuardAsync(Reset);
        previous.Click += async (_, _) => await GuardAsync(() => Load(Math.Max(0, offset - 100)));
        next.Click += async (_, _) => await GuardAsync(() => Load(offset + 100));
        AddPage(title, glyph, page, () => { Sync(); return Load(0); }, commands);
    }

    private FrameworkElement Trends(JsonElement data)
    {
        var points = data.GetProperty("points").EnumerateArray().ToArray();
        var chart = new Grid { Height = 124, ColumnSpacing = 4 };
        int peak = Math.Max(1, points.Max(d => d.GetProperty("count").GetInt32()));
        foreach (var day in points)
        {
            int n = day.GetProperty("count").GetInt32();
            string date = day.GetProperty("date").ToString();
            var bar = new Button
            {
                Background = (Brush)Application.Current.Resources["PreviewAccent"], Padding = new Thickness(0),
                Height = Math.Max(3, 120.0 * n / peak), MinHeight = 3, MinWidth = 0, MaxWidth = 88, IsEnabled = n > 0,
                VerticalAlignment = VerticalAlignment.Bottom, HorizontalAlignment = HorizontalAlignment.Stretch
            };
            string desc = $"{date} UTC   •   {n} records";
            AutomationProperties.SetName(bar, desc);
            ToolTipService.SetToolTip(bar, desc);
            bar.Click += (_, _) => { _criteria = _criteria with { Day = date }; GoTo(1); };
            Grid.SetColumn(bar, chart.ColumnDefinitions.Count);
            chart.ColumnDefinitions.Add(new ColumnDefinition());
            chart.Children.Add(bar);
        }
        var counts = points.Select(d => d.GetProperty("count").GetInt32()).ToArray();
        var period = points.Length == 1 ? $"{points[0].GetProperty("date")} UTC" :
            $"{points[0].GetProperty("date")} – {points[^1].GetProperty("date")} UTC";
        var chartCard = Stack(Row(new Grid(), TitleText("Daily activity"), ActionButton("Open timeline", () => Timeline(_criteria))),
            Note(period));
        if (counts.Any(n => n > 0))
        {
            chartCard.Children.Add(chart);
            var readings = RustyUi.Toolbar(RustyUi.Badge($"Peak day · {counts.Max():N0} records"));
            if (counts.Length >= 7) readings.Children.Add(RustyUi.Badge($"Last 7 days · {counts.TakeLast(7).Sum():N0}"));
            if (counts.Length >= 14) readings.Children.Add(RustyUi.Badge($"Previous 7 days · {counts.TakeLast(14).Take(7).Sum():N0}"));
            chartCard.Children.Add(readings);
        }
        else chartCard.Children.Add(Body("Matching records fall outside the chart period. Open the timeline for older records."));
        chartCard.Children.Add(Note("Select a day or type for its timeline. Counts are records, not unique incidents."));
        var breakdown = Stack(Heading("By type · all matching dates"));
        var types = new StackPanel();
        foreach (var item in data.GetProperty("counts").EnumerateArray())
        {
            var kind = item.GetProperty("kind").ToString();
            int n = item.GetProperty("count").GetInt32();
            var meter = new ProgressBar { Maximum = data.GetProperty("total").GetInt32(), Value = n,
                VerticalAlignment = VerticalAlignment.Center };
            AutomationProperties.SetName(meter, $"{kind}, {n} records");
            var label = RustyUi.Cell(kind);
            label.TextWrapping = TextWrapping.Wrap;
            var line = RustyUi.Cells((label, 1.5), (meter, 1.1), (RustyUi.Cell(n.ToString("N0"), true), .65));
            types.Children.Add(RecordAction($"Show {n:N0} {kind} records in timeline", line,
                () => Timeline(_criteria with { Kind = kind })));
        }
        breakdown.Children.Add(types);
        var latest = data.GetProperty("latest");
        var recent = Stack(Heading("Most recent match"), Body(latest.GetProperty("title").ToString()),
            RustyUi.Toolbar(RustyUi.Badge(latest.GetProperty("kind").ToString()), RustyUi.Badge(latest.GetProperty("source").ToString())),
            Note($"{latest.GetProperty("at")} UTC"), ActionButton("Inspect latest record", () => Timeline(_criteria)));
        return Stack(Card(chartCard), RustyUi.Pair(Card(breakdown), Card(recent), 690, 1.1));
    }

    private static Grid ResultRow(bool repeats, JsonElement? record = null)
    {
        TextBlock Field(string text, bool numeric = false, bool muted = false)
        {
            var cell = RustyUi.Cell(text, numeric, muted || !record.HasValue);
            cell.TextWrapping = TextWrapping.Wrap;
            cell.MaxLines = 2;
            return cell;
        }
        Grid row;
        if (repeats)
        {
            row = RustyUi.Cells((Field(record?.GetProperty("key").ToString() ?? "Group"), 1.8),
                (Field(record?.GetProperty("latest").ToString() ?? "Latest · UTC"), 1.15),
                (Field(record?.GetProperty("count").ToString() ?? "Matches", true), .78));
        }
        else if (record is JsonElement item)
        {
            var subject = Stack(Field(item.GetProperty("title").ToString()), Field(item.GetProperty("source").ToString(), muted: true));
            var category = Stack(Field(item.GetProperty("kind").ToString()));
            if (item.GetProperty("code").GetString() is { Length: > 0 } code) category.Children.Add(Field(code, muted: true));
            subject.Spacing = category.Spacing = 2;
            row = RustyUi.Cells((Field(item.GetProperty("at").ToString()), 1.1), (subject, 1.7), (category, 1.2));
        }
        else row = RustyUi.Cells((Field("Time · UTC"), 1.1), (Field("Record / source"), 1.7), (Field("Type / code"), 1.2));
        if (!record.HasValue) row.Margin = new Thickness(12, 0, 14, 0);
        return row;
    }

    private (Grid Panes, ListView List, ScrollViewer Detail) ListResults(JsonElement data, bool repeats)
    {
        var rows = data.GetProperty("rows").EnumerateArray().ToArray();
        var detail = new ScrollViewer();
        var list = new ListView { ItemContainerStyle = StyleFor("ResultItem"), MaxHeight = 420 };
        foreach (var r in rows)
        {
            string title = repeats ? $"{r.GetProperty("count")} matches   •   {r.GetProperty("key")}" :
                $"{r.GetProperty("at")} UTC   •   {r.GetProperty("kind")}\n{r.GetProperty("title")}";
            string subtitle = repeats ? $"{r.GetProperty("first")} – {r.GetProperty("latest")} UTC" :
                $"{r.GetProperty("source")}   {r.GetProperty("code")}";
            var entry = new ListViewItem { Content = ResultRow(repeats, r) };
            AutomationProperties.SetName(entry, $"{title}\n{subtitle}");
            ToolTipService.SetToolTip(entry, repeats ? $"{title}\n{subtitle}" :
                $"{r.GetProperty("title")}\n{r.GetProperty("reference")}\n{r.GetProperty("module")}");
            list.Items.Add(entry);
        }
        AutomationProperties.SetName(list, repeats ? "Repeated signatures" : "Timeline, newest first");
        list.SelectionChanged += async (_, _) => await GuardAsync(async () =>
        {
            if (list.SelectedIndex < 0) return;
            var r = rows[list.SelectedIndex];
            if (!repeats)
            {
                await EventDetails(detail, r.GetProperty("id").GetInt32());
                return;
            }
            detail.Content = Card(Stack(TitleText(r.GetProperty("key").ToString()),
                Fact("Matches", r.GetProperty("count").ToString()),
                Fact("First · UTC", r.GetProperty("first").ToString()), Fact("Latest · UTC", r.GetProperty("latest").ToString()),
                Fact("Distinct report IDs", r.GetProperty("known").ToString()),
                Note("An identified report counts once per group. Other sources may still describe one incident more than once."),
                ActionButton("Show matching records", () =>
                {
                    _criteria = _criteria with { Group = r.GetProperty("key").ToString() };
                    GoTo(1);
                    return Task.CompletedTask;
                }, true)));
            detail.ChangeView(null, 0, null);
        });
        if (rows.Length > 0) list.SelectedIndex = 0;
        return (RustyUi.Pair(Card(Stack(ResultRow(repeats), list)), detail, 810, 1.18), list, detail);
    }

    private async Task EventDetails(ScrollViewer detail, int id, int? original = null)
    {
        int token = ++_inspection, report = _version;
        detail.Content = Note("Loading event evidence…");
        var item = await CallAsync(new { op = "event", id });
        if (token != _inspection || report != _version) return;
        var content = Stack(TitleText(item.GetProperty("title").ToString()),
            RustyUi.Toolbar(RustyUi.Badge(item.GetProperty("kind").ToString()), Note($"{item.GetProperty("at")} UTC")),
            Body(item.GetProperty("reference").ToString()));
        var actions = RustyUi.Toolbar();
        if (original is int first && first != id)
            actions.Children.Add(ActionButton("Back to selected event", () => EventDetails(detail, first)));
        actions.Children.Add(ActionButton("Copy event locally", async () =>
        {
            if (!await ConfirmAsync("Copy this event summary?", "Names, file paths, messages and IDs may be private. The copy will be excluded from clipboard history and roaming.", "Copy locally")) return;
            var package = new DataPackage();
            package.SetText(item.GetProperty("summary").ToString());
            if (!Clipboard.SetContentWithOptions(package, new ClipboardContentOptions { IsAllowedInHistory = false, IsRoamable = false }))
                throw new InvalidOperationException("The Windows clipboard is unavailable.");
            Notify("Event copied to the local clipboard.");
        }));
        content.Children.Add(actions);
        foreach (var (key, label) in new[] { ("module", "Module"), ("code", "Code"), ("report", "Report ID") })
            if (item.GetProperty(key).GetString() is { Length: > 0 } value) content.Children.Add(Fact(label, value));
        if (item.GetProperty("details").GetString() is { Length: > 0 } details)
            content.Children.Add(RustyUi.Inset(Stack(Heading("Details"), Body(details))));
        content.Children.Add(Heading("Next checks"));
        content.Children.Add(Body(item.GetProperty("advice").ToString()));
        content.Children.Add(Heading("Related evidence"));
        var related = item.GetProperty("related").EnumerateArray().ToArray();
        content.Children.Add(Note(related.Length == 0 ? "No matching report IDs or nearby records." :
            "Up to 16 records across the complete report. Timing alone does not establish a cause."));
        foreach (var other in related)
        {
            string title = other.GetProperty("title").ToString();
            string reason = $"{other.GetProperty("reason")}   •   {other.GetProperty("source")}   •   {other.GetProperty("kind")}";
            string when = $"{other.GetProperty("at")} UTC";
            var context = RustyUi.Cell(reason, muted: true);
            context.TextWrapping = TextWrapping.Wrap;
            var link = Stack(RustyUi.Cell(title), context, RustyUi.Cell(when, muted: true));
            link.Spacing = 3;
            content.Children.Add(RecordAction($"Inspect {title}, {when}. {reason}",
                Row(new Grid(), link, new FontIcon { Glyph = "\uE76C", FontSize = 12 }),
                () => EventDetails(detail, other.GetProperty("id").GetInt32(), original ?? id)));
        }
        detail.Content = Card(content);
        detail.ChangeView(null, 0, null);
    }

    private void AddDump(UIElement commands)
    {
        var empty = RustyUi.Empty("\uE8B7", "No dump selected",
            "Choose a local .dmp or .mdmp file to inspect its header and compare it with a loaded timeline.");
        var display = new Border { Child = empty };
        var clear = new Button { Content = "Clear header", IsEnabled = false };
        clear.Click += (_, _) => { display.Child = empty; clear.IsEnabled = false; };
        var choose = ActionButton("Choose dump…", () => Exclusive(async () =>
        {
            string? path = await OpenFileAsync(".dmp", ".mdmp");
            if (path == null) return;
            var header = await CallAsync(new { op = "header", path });
            var panel = Stack(TitleText(header.GetProperty("name").ToString()),
                Fact("Size", $"{header.GetProperty("size").GetUInt64():N0} bytes"));
            var fields = header.GetProperty("fields");
            foreach (var field in fields.EnumerateObject())
                if (field.Value.ValueKind != JsonValueKind.Null) panel.Children.Add(Fact(field.Name, field.Value.ToString()));
            panel.Children.Add(Note("Header declarations only. Neither file completeness nor an event association is verified. Choosing a match resets other timeline filters."));
            var actions = RustyUi.Toolbar();
            if (fields.TryGetProperty("Stop code", out var code))
                actions.Children.Add(ActionButton("Find stop code in timeline", () => Timeline(new(Query: code.ToString()))));
            if (fields.TryGetProperty("Header time (UTC)", out var time) && time.ValueKind == JsonValueKind.String)
                actions.Children.Add(ActionButton("Show this UTC day", () => Timeline(new(Day: time.ToString()[..10]))));
            if (actions.Children.Count > 0) panel.Children.Add(actions);
            display.Child = Card(panel);
            clear.IsEnabled = true;
        }), true);
        var controls = Card(Stack(Heading("Local dump metadata"), RustyUi.Toolbar(choose, clear),
            Body("Read at most the first 64 bytes of a Windows minidump or PAGE dump. No memory streams, stacks or symbols are read."),
            Note("This is not a diagnosis. Header data stays out of report exports.")));
        controls.VerticalAlignment = VerticalAlignment.Top;
        AddPage("Dump header", "\uE8B7", new ScrollViewer { Content = RustyUi.Pair(controls, display, 715, .77) }, commands: commands);
    }

    private void AddSources(UIElement commands)
    {
        var cards = Stack();
        AddPage("Sources", "\uE946", new ScrollViewer { Content = cards }, async () =>
        {
            cards.Children.Clear();
            cards.Children.Add(Body("Loading source coverage…"));
            int version = _version;
            var sources = await CallAsync(new { op = "sources" });
            if (version != _version) return;
            cards.Children.Clear();
            cards.Children.Add(Note(_loaded ? _origin : "No live queries have run. Choose Scan this PC to read these sources."));
            var table = Stack();
            Grid SourceRow(string name, string count, string skipped, string state, FrameworkElement action, bool header = false)
            {
                var sourceName = RustyUi.Cell(name, muted: header);
                sourceName.TextWrapping = TextWrapping.Wrap;
                var status = RustyUi.Cell(state, muted: header);
                status.TextWrapping = TextWrapping.Wrap;
                return Row(new Grid(), RustyUi.Cells((sourceName, 1.65), (RustyUi.Cell(count, true, header), 1),
                    (RustyUi.Cell(skipped, true, header), 1), (status, 1.42)), action);
            }
            if (_loaded) table.Children.Add(SourceRow("Source", "Records", "Skipped", "Coverage", new Grid { Width = 34 }, true));
            foreach (var source in sources.EnumerateArray())
            {
                string name = source.GetProperty("name").ToString();
                var box = new StackPanel { Spacing = 4 };
                if (_loaded)
                {
                    var coverage = source.GetProperty("coverage");
                    bool collected = coverage.ValueKind == JsonValueKind.Object;
                    int count = source.GetProperty("count").GetInt32();
                    string? error = collected ? coverage.GetProperty("error").GetString() : null;
                    bool limited = collected && coverage.GetProperty("limited").GetBoolean();
                    string state = !collected ? "Not collected" : error != null ? "Unavailable" : limited ? "Limited" : "Collected";
                    var open = IconButton("\uE76C", $"Show all {name} records in timeline");
                    open.IsEnabled = count > 0;
                    open.Click += async (_, _) => await Timeline(new(Source: name));
                    box.Children.Add(SourceRow(name, collected || count > 0 ? count.ToString("N0") : "—",
                        collected ? coverage.GetProperty("skipped").GetUInt32().ToString("N0") : "—", state, open));
                    if (limited) box.Children.Add(Body("Collection limit reached. Older records may be missing."));
                    if (error != null) box.Children.Add(Body($"Unavailable: {error}"));
                }
                else box.Children.Add(Heading(name));
                box.Children.Add(Note(source.GetProperty("description").ToString()));
                table.Children.Add(box);
            }
            cards.Children.Add(Card(table));
            cards.Children.Add(Note("Missing records do not rule out a crash. Log retention, Windows policy and inaccessible reports can limit these results."));
            cards.Children.Add(RustyUi.Pair(Card(Stack(Heading("Report limits and privacy"),
                Body("Open one local Crash JSON file (rusty.crash/1, UTF-8, up to 24 MiB and 6,500 records). Reports may contain names, IDs, event messages, paths and source errors. Scan results stay in memory until exported."),
                Note("Live reads cover up to 1,600 Application and 1,000 System events, 1,500 Reliability entries, and recent Report.wer metadata. Some fields may be shortened. No uploads, repairs or elevated commands."))),
                Card(Stack(Heading("Keyboard shortcuts"), Fact("Scan", "F5"), Fact("Open", "Ctrl+O"), Fact("Export", "Ctrl+E"),
                    Fact("Search", "Ctrl+F"), Fact("Apply filters", "Enter"), Fact("Reset filters", "Esc"))), 655, 1.4));
        }, commands);
    }
}
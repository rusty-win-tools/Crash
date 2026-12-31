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

    private static StackPanel Line(params UIElement[] controls)
    {
        var panel = Stack(controls);
        panel.Orientation = Orientation.Horizontal;
        return panel;
    }

    private static Grid Columns(params FrameworkElement[] elements)
    {
        var grid = new Grid { ColumnSpacing = 12 };
        foreach (var element in elements)
        {
            Grid.SetColumn(element, grid.ColumnDefinitions.Count);
            grid.ColumnDefinitions.Add(new ColumnDefinition());
            grid.Children.Add(element);
        }
        return grid;
    }

    private static Grid Panel(FrameworkElement top, FrameworkElement body)
    {
        var grid = new Grid { RowSpacing = 12 };
        grid.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        grid.RowDefinitions.Add(new RowDefinition());
        Grid.SetRow(body, 1);
        grid.Children.Add(top);
        grid.Children.Add(body);
        return grid;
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
        var command = Line();
        var progress = new ProgressBar { IsIndeterminate = true, Visibility = Visibility.Collapsed };
        var status = Body("");
        bool unsaved = false, stopping = false;
        var cancel = ActionButton("Cancel scan", async () =>
        {
            if (stopping) return;
            stopping = true;
            status.Text = "Stopping the history scan…";
            await CallAsync(new { op = "cancel" });
        });
        cancel.Visibility = Visibility.Collapsed;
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
            progress.Visibility = Visibility.Visible;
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
                progress.Visibility = cancel.Visibility = Visibility.Collapsed;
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
        AddResults("Trends", "\uE9D2", "trends", Trends, command, Stack(status, progress, cancel));
        AddResults("Timeline", "\uE81C", "timeline", data => ListResults(data, false), command);
        AddResults("Repeats", "\uE8FD", "repeats", data => ListResults(data, true), command);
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

    private void AddResults(string title, string glyph, string op, Func<JsonElement, FrameworkElement> draw,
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
        var info = Body("");
        var count = Caption("");
        var body = new Grid();
        var previous = new Button { Content = "Previous", IsEnabled = false };
        var next = new Button { Content = "Next", IsEnabled = false };
        int offset = 0, version = 0;
        var reset = new Button { Content = "Reset" };
        var apply = new Button { Content = "Apply filters", Style = StyleFor("AccentButtonStyle") };
        var coverage = ActionButton("Review sources", () => { GoTo(4); return Task.CompletedTask; });
        var clearDay = new Button { Content = "Clear day" };
        var clearGroup = new Button { Content = "Clear group" };
        var groupKey = Caption("");
        groupKey.TextWrapping = TextWrapping.NoWrap;
        groupKey.TextTrimming = TextTrimming.CharacterEllipsis;
        var scope = Row(Line(clearDay, clearGroup), groupKey, new Grid());
        var filters = Stack(Row(new Grid(), info, coverage), Columns(query, kind, source, range),
            Row(Line(apply, reset, grouping), count, Line(previous, next)), scope);
        var top = Stack();
        if (progress != null) top.Children.Add(progress);
        top.Children.Add(filters);
        async Task Load(int from)
        {
            int token = ++version, report = _version;
            filters.Visibility = ShowIf(_loaded);
            body.Children.Clear();
            if (!_loaded)
            {
                var intro = Stack(Heading("What failed, and when?"),
                    Body("Scan this PC on Trends to read Windows logs, reliability history and Report.wer metadata. You can also open or drop one local Crash JSON report up to 24 MiB."),
                    Body("Nothing is scanned on launch. Reports can reveal private names, paths and event messages. No repairs or uploads are performed."));
                if (op != "trends") intro.Children.Add(ActionButton("Go to Trends", () => { GoTo(0); return Task.CompletedTask; }));
                body.Children.Add(new ScrollViewer { Content = Card(intro) });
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
            ToolTipService.SetToolTip(groupKey, groupKey.Text);
            previous.IsEnabled = next.IsEnabled = false;
            var data = await CallAsync(new { op, query = f.Query, kind = f.Kind, source = f.Source,
                days = f.Days, day = f.Day, group = f.Group, mode = f.Mode, offset = from });
            if (version != token || _version != report) return;
            offset = from;
            int total = data.GetProperty("total").GetInt32();
            previous.Visibility = next.Visibility = ShowIf(op != "trends" && total > 100);
            previous.IsEnabled = offset > 0;
            next.IsEnabled = offset + 100 < total;
            count.Text = total > 100 && op != "trends" ? $"{offset + 1}–{Math.Min(total, offset + 100)} of {total}" : $"{total} matches";
            if (total == 0) body.Children.Add(Body(op == "repeats" ?
                "No repeated crashes, hangs or blue screens for this grouping. Try a broader filter." : "No matching records. Reset the filters or check Sources."));
            else body.Children.Add(draw(data));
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
        AddPage(title, glyph, Panel(top, body), () => { Sync(); return Load(0); }, commands);
    }

    private FrameworkElement Trends(JsonElement data)
    {
        var points = data.GetProperty("points").EnumerateArray().ToArray();
        var chart = new Grid { Height = 88, ColumnSpacing = 4 };
        int peak = Math.Max(1, points.Max(d => d.GetProperty("count").GetInt32()));
        foreach (var day in points)
        {
            int n = day.GetProperty("count").GetInt32();
            string date = day.GetProperty("date").ToString();
            var bar = new Button
            {
                Background = (Brush)Application.Current.Resources["PreviewAccent"], Padding = new Thickness(0),
                Height = Math.Max(3, 85.0 * n / peak), MinHeight = 3, MinWidth = 0, IsEnabled = n > 0,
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
        var caption = points.Length == 1 ? $"{points[0].GetProperty("date")} UTC   •   {counts[0]} matching records" :
            $"{points[0].GetProperty("date")} – {points[^1].GetProperty("date")} UTC    •    Last 7 days {counts.TakeLast(7).Sum()}";
        if (counts.Length >= 14) caption += $"    •    Previous 7 days {counts.TakeLast(14).Take(7).Sum()}";
        var breakdown = Stack(Heading("All matching dates"));
        foreach (var item in data.GetProperty("counts").EnumerateArray())
        {
            var kind = item.GetProperty("kind").ToString();
            int n = item.GetProperty("count").GetInt32();
            var meter = new ProgressBar { Maximum = data.GetProperty("total").GetInt32(), Value = n };
            AutomationProperties.SetName(meter, $"{kind}, {n} records");
            var action = ActionButton(kind, () =>
            {
                _criteria = _criteria with { Kind = kind };
                GoTo(1);
                return Task.CompletedTask;
            });
            action.Width = 172;
            breakdown.Children.Add(Row(action, meter, Label(n.ToString("N0"))));
        }
        var latest = data.GetProperty("latest");
        breakdown.Children.Add(Heading("Most recent match"));
        breakdown.Children.Add(Body($"{latest.GetProperty("title")}    •    {latest.GetProperty("at")} UTC\n{latest.GetProperty("kind")}   •   {latest.GetProperty("source")}"));
        breakdown.Children.Add(ActionButton("Inspect latest record", () => Timeline(_criteria)));
        return new ScrollViewer { Content = Stack(Card(Stack(Row(Heading("Daily activity"), new Grid(),
            ActionButton("Open timeline", () => Timeline(_criteria))), chart, Body(caption),
            Body("Chart ends at capture or the selected day. Select a day or event type to see its timeline. Counts are records, not unique incidents."))), Card(breakdown)) };
    }

    private FrameworkElement ListResults(JsonElement data, bool repeats)
    {
        var rows = data.GetProperty("rows").EnumerateArray().ToArray();
        var detail = new ScrollViewer();
        var list = new ListView();
        foreach (var r in rows)
        {
            string title = repeats ? $"{r.GetProperty("count")} matches   •   {r.GetProperty("key")}" :
                $"{r.GetProperty("at")} UTC   •   {r.GetProperty("kind")}\n{r.GetProperty("title")}";
            string subtitle = repeats ? $"{r.GetProperty("first")} – {r.GetProperty("latest")} UTC" :
                $"{r.GetProperty("source")}   {r.GetProperty("code")}";
            var entry = new ListViewItem { Content = $"{title}\n{subtitle}" };
            ToolTipService.SetToolTip(entry, repeats ? title :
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
            detail.Content = Card(Stack(Heading($"{r.GetProperty("count")} matches"), Body(r.GetProperty("key").ToString()),
                Body($"First   {r.GetProperty("first")} UTC\nLatest   {r.GetProperty("latest")} UTC\nDistinct known report IDs   {r.GetProperty("known")}"),
                Body("An identified report counts once per group. Other sources may still describe one incident more than once."),
                ActionButton("Show matching records", () =>
                {
                    _criteria = _criteria with { Group = r.GetProperty("key").ToString() };
                    GoTo(1);
                    return Task.CompletedTask;
                }, true)));
        });
        list.SelectedIndex = 0;
        return Columns(list, detail);
    }

    private async Task EventDetails(ScrollViewer detail, int id, int? original = null)
    {
        int token = ++_inspection, report = _version;
        detail.Content = Body("Loading event evidence…");
        var item = await CallAsync(new { op = "event", id });
        if (token != _inspection || report != _version) return;
        var content = Stack(Heading(item.GetProperty("kind").ToString()), Body(item.GetProperty("title").ToString()),
            Body($"{item.GetProperty("at")} UTC\n{item.GetProperty("reference")}"));
        if (original is int first && first != id)
            content.Children.Add(ActionButton("Back to selected event", () => EventDetails(detail, first)));
        foreach (var (key, label) in new[] { ("module", "Module"), ("code", "Code"), ("report", "Report ID"), ("details", "Details") })
            if (item.GetProperty(key).GetString() is { Length: > 0 } value) content.Children.Add(Body($"{label}: {value}"));
        content.Children.Add(ActionButton("Copy event locally", async () =>
        {
            if (!await ConfirmAsync("Copy this event summary?", "Names, file paths, messages and IDs may be private. The copy will be excluded from clipboard history and roaming.", "Copy locally")) return;
            var package = new DataPackage();
            package.SetText(item.GetProperty("summary").ToString());
            if (!Clipboard.SetContentWithOptions(package, new ClipboardContentOptions { IsAllowedInHistory = false, IsRoamable = false }))
                throw new InvalidOperationException("The Windows clipboard is unavailable.");
            Notify("Event copied to the local clipboard.");
        }));
        content.Children.Add(Heading("Next checks"));
        content.Children.Add(Body(item.GetProperty("advice").ToString()));
        content.Children.Add(Heading("Related evidence"));
        var related = item.GetProperty("related").EnumerateArray().ToArray();
        content.Children.Add(Body(related.Length == 0 ? "No matching report IDs or nearby records." :
            "Up to 16 records across the complete report. Timing alone does not establish a cause."));
        foreach (var other in related)
        {
            content.Children.Add(Body($"{other.GetProperty("reason")}   •   {other.GetProperty("source")}   •   {other.GetProperty("kind")}\n{other.GetProperty("title")}"));
            content.Children.Add(ActionButton($"Inspect {other.GetProperty("at")} UTC", () => EventDetails(detail, other.GetProperty("id").GetInt32(), original ?? id)));
        }
        detail.Content = Card(content);
        detail.ChangeView(null, 0, null);
    }

    private void AddDump(UIElement commands)
    {
        var display = Stack();
        var clear = new Button { Content = "Clear header", IsEnabled = false };
        clear.Click += (_, _) => { display.Children.Clear(); clear.IsEnabled = false; };
        var choose = ActionButton("Choose dump…", () => Exclusive(async () =>
        {
            string? path = await OpenFileAsync(".dmp", ".mdmp");
            if (path == null) return;
            var header = await CallAsync(new { op = "header", path });
            var panel = Stack(Heading(header.GetProperty("name").ToString()),
                Body($"{header.GetProperty("size").GetUInt64():N0} bytes"));
            var fields = header.GetProperty("fields");
            foreach (var field in fields.EnumerateObject())
                if (field.Value.ValueKind != JsonValueKind.Null) panel.Children.Add(Body($"{field.Name}    •    {field.Value}"));
            panel.Children.Add(Caption("Header declarations only. Compare with a loaded report; neither file completeness nor an event association is verified. Choosing a match resets other timeline filters."));
            if (fields.TryGetProperty("Stop code", out var code))
                panel.Children.Add(ActionButton("Search timeline for this stop code", () => Timeline(new(Query: code.ToString()))));
            if (fields.TryGetProperty("Header time (UTC)", out var time) && time.ValueKind == JsonValueKind.String)
                panel.Children.Add(ActionButton("Show timeline on this UTC day", () => Timeline(new(Day: time.ToString()[..10]))));
            display.Children.Clear();
            display.Children.Add(Card(panel));
            clear.IsEnabled = true;
        }), true);
        AddPage("Dump header", "\uE8B7", new ScrollViewer { Content = Stack(
            Card(Stack(Heading("Local dump metadata"),
                Body("Read at most the first 64 bytes of a Windows minidump or PAGE dump. No memory streams, stacks or symbols are read. This is not a diagnosis and stays out of exports."), Line(choose, clear))), display) }, commands: commands);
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
            cards.Children.Add(Body(_loaded ? _origin : "No live queries have run. Choose Scan this PC to read these sources."));
            foreach (var source in sources.EnumerateArray())
            {
                var box = Stack(Heading(source.GetProperty("name").ToString()), Body(source.GetProperty("description").ToString()));
                if (_loaded)
                {
                    var coverage = source.GetProperty("coverage");
                    if (coverage.ValueKind == JsonValueKind.Null) box.Children.Add(Body("Not collected in this report."));
                    else
                    {
                        box.Children.Add(Body($"{source.GetProperty("count")} records   •   {coverage.GetProperty("skipped")} skipped"));
                        if (coverage.GetProperty("limited").GetBoolean()) box.Children.Add(Body("Collection limit reached. Older records may be missing."));
                        if (coverage.GetProperty("error").GetString() is string error) box.Children.Add(Body($"Unavailable: {error}"));
                        if (source.GetProperty("count").GetInt32() > 0)
                            box.Children.Add(ActionButton("Show all records from this source", () => Timeline(new(Source: source.GetProperty("name").ToString()))));
                    }
                }
                cards.Children.Add(Card(box));
            }
            cards.Children.Add(Body("Missing records do not rule out a crash. Log retention, Windows policy and inaccessible reports can limit these results."));
            cards.Children.Add(Card(Stack(Heading("Report limits and privacy"),
                Body("Open one local Crash JSON file (rusty.crash/1, UTF-8, up to 24 MiB and 6,500 records). Reports may contain names, IDs, event messages, paths and source errors. Scan results stay in memory until exported."),
                Body("Live reads cover up to 1,600 Application and 1,000 System events, 1,500 Reliability entries, and recent Report.wer metadata. Some fields may be shortened. No uploads, repairs or elevated commands."),
                Caption("F5 scan   •   Ctrl+O open   •   Ctrl+E export   •   Ctrl+F search   •   Enter apply   •   Esc reset"))));
        }, commands);
    }
}
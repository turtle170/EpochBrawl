using System.Diagnostics;
using System.Text.Json;
using System.Text.Json.Nodes;
using Avalonia;
using Avalonia.Automation;
using Avalonia.Controls;
using Avalonia.Controls.Primitives;
using Avalonia.Layout;
using Avalonia.Media;
using Avalonia.Platform.Storage;

namespace EpochBrawl;

/// <summary>Sends commands to the engine and remembers the last error for the status bar.</summary>
internal sealed class EngineLink(Native.Engine engine)
{
    public Native.Engine Engine { get; } = engine;
    public string Error { get; private set; } = "";
    private DateTime _errorUntil;

    public bool Send(string command, params (string Key, JsonNode? Value)[] fields)
    {
        var json = new JsonObject { ["cmd"] = command };
        foreach (var (key, value) in fields) json[key] = value;
        if (Engine.Command(json.ToJsonString()))
            return true;
        Fail(Engine.LastError());
        return false;
    }

    public void Fail(string message)
    {
        Error = message;
        _errorUntil = DateTime.UtcNow.AddSeconds(6);
    }

    public string RecentError => DateTime.UtcNow < _errorUntil ? Error : "";
}

internal static class Ui
{
    public static Button Button(string text, Action click, string? help = null)
    {
        var button = new Button
        {
            Content = text,
            HorizontalAlignment = HorizontalAlignment.Stretch,
            HorizontalContentAlignment = HorizontalAlignment.Left,
        };
        if (help is not null)
        {
            ToolTip.SetTip(button, help);
            AutomationProperties.SetHelpText(button, help);
        }

        button.Click += (_, _) => click();
        return button;
    }

    public static TextBlock Heading(string text) =>
        new() { Text = text, FontWeight = FontWeight.SemiBold, Margin = new Thickness(0, 10, 0, 2) };

    public static void Select(Button button, bool selected) => button.Classes.Set("accent", selected);

    public static string Text(this JsonElement element, string key) => element.GetProperty(key).GetString() ?? "";
}

/// <summary>Left panel: one tab for who to place, one for shaping the map.</summary>
internal sealed class Palette : TabControl
{
    private static readonly (string Name, Color Color)[] SideColors =
    [
        ("Red", Color.FromRgb(235, 64, 56)), ("Blue", Color.FromRgb(64, 128, 242)),
        ("Yellow", Color.FromRgb(250, 194, 46)), ("Green", Color.FromRgb(89, 204, 89)),
    ];

    private static readonly int[] Squads = [1, 4, 9, 16, 25];

    private readonly EngineLink _link;
    private readonly StackPanel _fighters = new() { Spacing = 2 };
    private readonly StackPanel _card = new() { Spacing = 3 };
    private readonly StackPanel _buildings = new() { Spacing = 2 };
    private readonly List<Button> _sides = [];
    private readonly List<Button> _squads = [];
    private readonly Dictionary<string, Button> _tools = [];
    private readonly StackPanel _sidePanel = new();
    private readonly Button _remove;
    private readonly TextBlock _problem = new() { TextWrapping = TextWrapping.Wrap, FontSize = 12, Foreground = Brushes.Firebrick };
    private int _selected;
    private int _armedKind = -1;
    private DateTime _armedUntil;
    private string _notice = "";
    private string _cardShown = "";

    protected override Type StyleKeyOverride => typeof(TabControl);

    public Palette(EngineLink link)
    {
        _link = link;
        Width = 232;

        var swatches = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 4 };
        for (var i = 0; i < SideColors.Length; i++)
        {
            var side = i;
            var button = Small(new Border { Width = 18, Height = 18, Background = new SolidColorBrush(SideColors[i].Color) },
                SideColors[i].Name + " side", () => _link.Send("side", ("side", side)));
            _sides.Add(button);
            swatches.Children.Add(button);
        }

        _sidePanel.Children.Add(Ui.Heading("Side"));
        _sidePanel.Children.Add(swatches);

        var squads = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 4 };
        foreach (var size in Squads)
        {
            var button = Small(new TextBlock { Text = $"{size}" }, $"Place {size} per click", () => _link.Send("squad", ("size", size)));
            _squads.Add(button);
            squads.Children.Add(button);
        }

        var characters = new StackPanel { Spacing = 2 };
        characters.Children.Add(Ui.Button("Import character…", () => PickFolder("Choose a character folder", "import"),
            "A folder with character.json and sprite.png. Importing again updates it."));
        characters.Children.Add(Ui.Button("New character files…", () => PickFolder("Where should the starter folder go?", "example"),
            "Writes an example character you can edit"));
        _remove = Ui.Button("Remove this character", Remove, "Your own folder and what it learned are kept");
        _remove.IsVisible = false;
        characters.Children.Add(_remove);

        var fighters = new StackPanel { Margin = new Thickness(10, 0, 14, 10), Spacing = 2 };
        fighters.Children.Add(_sidePanel);
        fighters.Children.Add(Ui.Heading("Fighters per click"));
        fighters.Children.Add(squads);
        fighters.Children.Add(Ui.Heading("Fighter (keys 1-8)"));
        fighters.Children.Add(_fighters);
        fighters.Children.Add(_problem);
        fighters.Children.Add(new Border
        {
            BorderBrush = Brushes.Gray,
            BorderThickness = new Thickness(1),
            CornerRadius = new CornerRadius(6),
            Padding = new Thickness(10, 8),
            Margin = new Thickness(0, 8),
            Child = _card,
        });
        fighters.Children.Add(new Expander { Header = "Your characters", Content = characters, HorizontalAlignment = HorizontalAlignment.Stretch });

        var map = new StackPanel { Margin = new Thickness(10, 0, 14, 10), Spacing = 2 };
        map.Children.Add(Ui.Heading("Tools"));
        foreach (var (tool, label, help) in new[]
        {
            ("wall", "Paint walls", "Drag to build a wall"),
            ("water", "Paint water", "Water cannot be walked through"),
            ("erase", "Erase", "Removes fighters, walls, water and buildings"),
        })
        {
            var name = tool;
            var button = Ui.Button(label, () => _link.Send("tool", ("tool", name)), help);
            _tools[tool] = button;
            map.Children.Add(button);
        }

        map.Children.Add(Ui.Heading("Buildings"));
        map.Children.Add(_buildings);
        map.Children.Add(new TextBlock
        {
            Text = "Right-drag moves the view. Scroll zooms.",
            TextWrapping = TextWrapping.Wrap,
            Opacity = 0.6,
            FontSize = 12,
            Margin = new Thickness(0, 10, 0, 0),
        });

        var fightersTab = new TabItem { Header = "Fighters", FontSize = 16, Content = new ScrollViewer { Content = fighters, FontSize = 14 } };
        var mapTab = new TabItem { Header = "Map", FontSize = 16, Content = new ScrollViewer { Content = map, FontSize = 14 } };
        Items.Add(fightersTab);
        Items.Add(mapTab);
        SelectionChanged += (_, e) =>
        {
            // Coming back to the fighters means placing fighters again.
            if (e.Source == this && SelectedIndex == 0) _link.Send("tool", ("tool", "fighter"));
        };
    }

    private static Button Small(Control content, string name, Action click)
    {
        var button = new Button
        {
            Width = 36,
            Height = 30,
            Content = content,
            HorizontalContentAlignment = HorizontalAlignment.Center,
            VerticalContentAlignment = VerticalAlignment.Center,
            Padding = new Thickness(0),
        };
        AutomationProperties.SetName(button, name);
        ToolTip.SetTip(button, name);
        button.Click += (_, _) => click();
        return button;
    }

    private async void PickFolder(string title, string command)
    {
        try
        {
            if (TopLevel.GetTopLevel(this) is not { } top) return;
            var picked = await top.StorageProvider.OpenFolderPickerAsync(new FolderPickerOpenOptions { Title = title });
            if (picked.Count == 0 || picked[0].TryGetLocalPath() is not { } path) return;
            if (_link.Send(command, ("path", path)))
                _link.Fail(command == "import" ? "Character imported" : "Starter files written to my-character. Edit them, then import that folder.");
        }
        catch (Exception ex)
        {
            _link.Fail(ex.Message);
        }
    }

    private void Remove()
    {
        // A second press confirms.
        if (_armedKind == _selected && DateTime.UtcNow < _armedUntil)
        {
            _armedKind = -1;
            _link.Send("remove_character", ("kind", _selected));
            return;
        }

        _armedKind = _selected;
        _armedUntil = DateTime.UtcNow.AddSeconds(4);
        _remove.Content = "Press again to remove";
    }

    /// <summary>The selected fighter's numbers and moves.</summary>
    private void ShowCard(JsonElement type)
    {
        var generation = type.TryGetProperty("generation", out var g) ? g.GetInt64() : 0;
        var key = type.Text("name") + generation + type.GetProperty("moves").GetRawText();
        if (key == _cardShown) return;
        _cardShown = key;
        _card.Children.Clear();
        _card.Children.Add(new TextBlock { Text = type.Text("name"), FontWeight = FontWeight.SemiBold, TextWrapping = TextWrapping.Wrap });
        _card.Children.Add(Faint($"{type.GetProperty("hp").GetDouble():0} health · speed {type.GetProperty("speed").GetDouble():0.#}"
            + (generation > 0 ? $" · generation {generation}" : "")));
        foreach (var move in type.GetProperty("moves").EnumerateArray())
        {
            var role = move.Text("role");
            var kind = move.Text("kind") switch
            {
                "projectile" => "shot",
                "dash" => "charge",
                "burst" => "all around",
                "wall" => "builds a wall",
                "trench" => "digs a trench",
                var other => other,
            };
            var amount = $"{move.GetProperty("power").GetDouble():0.#}";
            if (move.GetProperty("count").GetInt32() is > 1 and var count) amount = $"{count} × {amount}";
            var when = role switch
            {
                "Special" => "full meter",
                "M1" => "chain of 3",
                _ => $"every {move.GetProperty("cooldown").GetDouble():0.#} s",
            };
            _card.Children.Add(new TextBlock
            {
                Text = $"{role} · {move.Text("name")}",
                Margin = new Thickness(0, 5, 0, 0),
                TextWrapping = TextWrapping.Wrap,
            });
            // Building does no damage, so it has no number to show.
            var effect = move.Text("kind") is "wall" or "trench" ? kind : $"{kind}, {amount} {(kind == "heal" ? "healed" : "damage")}";
            _card.Children.Add(Faint($"{effect}, {when}"));
        }
    }

    private static TextBlock Faint(string text) => new() { Text = text, FontSize = 12, Opacity = 0.65, TextWrapping = TextWrapping.Wrap };

    public void Update(JsonElement state)
    {
        if (state.Text("notice") is { Length: > 0 } notice && notice != _notice)
        {
            _notice = notice;
            _link.Fail(notice);
        }

        var types = state.GetProperty("types");
        while (_fighters.Children.Count > types.GetArrayLength())
            _fighters.Children.RemoveAt(_fighters.Children.Count - 1);
        while (_fighters.Children.Count < types.GetArrayLength())
        {
            var kind = _fighters.Children.Count;
            var row = new DockPanel();
            var count = new TextBlock { Opacity = 0.75, Margin = new Thickness(6, 0, 0, 0) };
            DockPanel.SetDock(count, Dock.Right);
            row.Children.Add(count);
            row.Children.Add(new TextBlock { TextTrimming = TextTrimming.CharacterEllipsis });
            var button = Ui.Button("", () => _link.Send("select", ("kind", kind)));
            button.Content = row;
            button.HorizontalContentAlignment = HorizontalAlignment.Stretch;
            _fighters.Children.Add(button);
        }

        var tool = state.Text("tool");
        var selected = state.GetProperty("kind").GetInt32();
        var index = 0;
        foreach (var type in types.EnumerateArray())
        {
            var button = (Button)_fighters.Children[index];
            var row = (DockPanel)button.Content!;
            var count = type.GetProperty("count").GetInt32();
            var broken = type.GetProperty("problem").ValueKind == JsonValueKind.String;
            var name = (broken ? "⚠ " : "") + type.Text("name");
            ((TextBlock)row.Children[0]).Text = count > 0 ? $"×{count}" : "";
            ((TextBlock)row.Children[1]).Text = name;
            AutomationProperties.SetName(button, count > 0 ? $"{name}, {count} on the field" : name);
            Ui.Select(button, tool == "fighter" && index == selected);
            index++;
        }

        _selected = selected;
        var current = types[selected];
        ShowCard(current);
        _remove.IsVisible = current.GetProperty("custom").GetBoolean();
        if (_armedKind != selected || DateTime.UtcNow >= _armedUntil) _remove.Content = "Remove this character";
        var problem = current.GetProperty("problem");
        _problem.Text = problem.ValueKind == JsonValueKind.String ? $"Move switched off. {problem.GetString()}" : "";
        _problem.IsVisible = _problem.Text.Length > 0;

        if (_buildings.Children.Count == 0)
        {
            foreach (var building in state.GetProperty("buildings").EnumerateArray())
            {
                var i = _buildings.Children.Count;
                _buildings.Children.Add(Ui.Button(building.GetString() ?? "", () => _link.Send("building", ("index", i))));
            }
        }

        for (var i = 0; i < _buildings.Children.Count; i++)
            Ui.Select((Button)_buildings.Children[i], tool == "building" && state.GetProperty("building").GetInt32() == i);
        foreach (var (name, button) in _tools) Ui.Select(button, tool == name);
        for (var i = 0; i < _sides.Count; i++) Ui.Select(_sides[i], state.GetProperty("side").GetInt32() == i);
        for (var i = 0; i < _squads.Count; i++) Ui.Select(_squads[i], state.GetProperty("squad").GetInt32() == Squads[i]);
        _sidePanel.IsVisible = state.Text("mode") == "sandbox";
    }
}

/// <summary>Top bar: mode, map, time controls and the score.</summary>
internal sealed class TopBar : Border
{
    private static readonly string[] SideNames = ["Red", "Blue", "Yellow", "Green"];
    private static readonly double[] Speeds = [0.5, 1, 2, 4];

    private readonly EngineLink _link;
    private readonly ComboBox _mode = new() { ItemsSource = new[] { "Sandbox", "Team battle" } };
    private readonly ComboBox _map = new() { MinWidth = 120 };
    private readonly ComboBox _speed = new() { ItemsSource = new[] { "0.5×", "1×", "2×", "4×" } };
    private readonly Button _start;
    private readonly Button _pause;
    private readonly Button _mute;
    private readonly CheckBox _browser = new() { Content = "Browser play", VerticalAlignment = VerticalAlignment.Center };
    private readonly Button _open;
    private string _url = "";
    /// <summary>The score and messages; the window puts it under the battlefield.</summary>
    public TextBlock Status { get; } = new() { Margin = new Thickness(10, 5), TextWrapping = TextWrapping.Wrap };

    /// <summary>Shows or hides the learning panel.</summary>
    public ToggleButton Learning { get; } = new() { Content = "Learning", IsChecked = true };

    // Its label carries the speed while it is on, so the bar needs no second control.
    private readonly ToggleSwitch _unleashed = new() { OffContent = "Unleashed", OnContent = "Unleashed", MinWidth = 0 };
    /// <summary>When the speed on show was last measured; 0 while not measuring.</summary>
    private long _measured;
    private long _learnedThen;
    private bool _updating;
    private bool _paused;
    private bool _muted;

    public TopBar(EngineLink link)
    {
        _link = link;
        Padding = new Thickness(10, 6);
        AutomationProperties.SetName(_mode, "Mode");
        AutomationProperties.SetName(_map, "Map");
        AutomationProperties.SetName(_speed, "Speed");
        _mode.SelectionChanged += (_, _) =>
        {
            if (!_updating) _link.Send("mode", ("mode", _mode.SelectedIndex == 1 ? "team" : "sandbox"));
        };
        _map.SelectionChanged += (_, _) =>
        {
            if (!_updating && _map.SelectedItem is string name) _link.Send("map", ("name", name));
        };
        _speed.SelectionChanged += (_, _) =>
        {
            if (!_updating && _speed.SelectedIndex >= 0) _link.Send("speed", ("value", Speeds[_speed.SelectedIndex]));
        };
        _start = Ui.Button("Start", () => _link.Send("start"));
        _pause = Ui.Button("Pause", TogglePause, "P or Space");
        _mute = Ui.Button("Sound on", () => _link.Send("mute", ("on", !_muted)));
        var clear = Ui.Button("Clear", () => _link.Send("clear"), "Remove every fighter");

        ToolTip.SetTip(_browser, "Play from a web browser on this computer. Off unless you tick it.");
        _browser.IsCheckedChanged += (_, _) =>
        {
            if (!_updating) _link.Send("browser", ("on", _browser.IsChecked == true));
        };
        _open = Ui.Button("Open", OpenBrowser, "Open the game's private link in your browser");

        ToolTip.SetTip(Learning, "Show or hide the learning panel (L)");
        AutomationProperties.SetName(_unleashed, "Unleashed training");
        ToolTip.SetTip(_unleashed, "Train on every core at full priority; k/s counts thousands of steps learned each second. Expect heat, battery drain and some stutter.");
        _unleashed.IsCheckedChanged += (_, _) =>
        {
            if (!_updating) _link.Send("unleash", ("on", _unleashed.IsChecked == true));
        };
        // The battle's controls on the left, everything else on the right.
        var left = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 6 };
        left.Children.AddRange([_mode, _map, _start, _pause, _speed]);
        var right = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 6, HorizontalAlignment = HorizontalAlignment.Right };
        right.Children.AddRange([clear, _mute, _browser, _open, _unleashed, Learning]);
        var row = new DockPanel { LastChildFill = true };
        DockPanel.SetDock(left, Dock.Left);
        row.Children.Add(left);
        row.Children.Add(right);
        Child = row;
    }

    private async void OpenBrowser()
    {
        try
        {
            if (_url.Length > 0 && TopLevel.GetTopLevel(this) is { } top)
                await top.Launcher.LaunchUriAsync(new Uri(_url));
        }
        catch (Exception ex)
        {
            _link.Fail(ex.Message);
        }
    }

    public void TogglePause() => _link.Send("pause", ("on", !_paused));

    private void ShowSpeed(JsonElement learning)
    {
        _unleashed.IsVisible = learning.ValueKind == JsonValueKind.Object;
        if (!_unleashed.IsVisible) return;
        var on = learning.GetProperty("unleashed").GetBoolean();
        var learned = learning.GetProperty("learned").GetInt64();
        _unleashed.IsChecked = on;
        if (!on || _measured == 0)
        {
            _unleashed.OnContent = "Unleashed";
            _measured = on ? Stopwatch.GetTimestamp() : 0;
            _learnedThen = learned;
            return;
        }

        // Learning arrives in batches, so measure over a couple of seconds.
        var seconds = Stopwatch.GetElapsedTime(_measured).TotalSeconds;
        if (seconds < 2) return;
        _unleashed.OnContent = $"Unleashed {(learned - _learnedThen) / seconds / 1000:N0}k/s";
        _measured = Stopwatch.GetTimestamp();
        _learnedThen = learned;
    }

    public void Update(JsonElement state)
    {
        _updating = true;
        if (_map.ItemCount == 0)
            _map.ItemsSource = state.GetProperty("maps").EnumerateArray().Select(m => m.GetString()!).ToArray();
        _mode.SelectedIndex = state.Text("mode") == "team" ? 1 : 0;
        _map.SelectedItem = state.Text("map");
        _speed.SelectedIndex = Array.IndexOf(Speeds, state.GetProperty("speed").GetDouble());
        _url = state.GetProperty("browser").GetString() ?? "";
        _browser.IsChecked = _url.Length > 0;
        _open.IsVisible = _url.Length > 0;
        ShowSpeed(state.GetProperty("learning"));
        _updating = false;

        _paused = state.GetProperty("paused").GetBoolean();
        _muted = state.GetProperty("muted").GetBoolean();
        _pause.Content = _paused ? "Resume" : "Pause";
        _mute.Content = _muted ? "Sound off" : "Sound on";
        var team = state.Text("mode") == "team";
        _start.IsVisible = team;
        _start.IsEnabled = !state.GetProperty("running").GetBoolean();

        var sides = state.GetProperty("sides").EnumerateArray().Select(n => n.GetInt32()).ToArray();
        var score = string.Join("   ", sides.Select((n, i) => (n, i)).Where(s => s.n > 0).Select(s => $"{SideNames[s.i]} {s.n}"));
        if (state.GetProperty("winner") is { ValueKind: JsonValueKind.Number } winner)
            score = $"{SideNames[winner.GetInt32()]} wins!";
        else if (score.Length == 0)
            score = team ? "Place a team on each half, then press Start" : "Click the map to place fighters";
        if (state.GetProperty("full").GetBoolean()) score += "   (field is full)";
        Status.Text = _link.RecentError is { Length: > 0 } error ? error : score;
    }
}

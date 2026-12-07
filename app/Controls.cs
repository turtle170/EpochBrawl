using System.Text.Json;
using System.Text.Json.Nodes;
using Avalonia;
using Avalonia.Automation;
using Avalonia.Controls;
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

/// <summary>Left panel: who to place, for which side, and the map tools.</summary>
internal sealed class Palette : ScrollViewer
{
    private static readonly (string Name, Color Color)[] SideColors =
    [
        ("Red", Color.FromRgb(235, 64, 56)), ("Blue", Color.FromRgb(64, 128, 242)),
        ("Yellow", Color.FromRgb(250, 194, 46)), ("Green", Color.FromRgb(89, 204, 89)),
    ];

    private readonly EngineLink _link;
    private readonly StackPanel _fighters = new() { Spacing = 2 };
    private readonly StackPanel _buildings = new() { Spacing = 2 };
    private readonly List<Button> _sides = [];
    private readonly Dictionary<string, Button> _tools = [];
    private readonly StackPanel _sidePanel = new();
    private readonly Button _remove;
    private readonly TextBlock _problem = new() { TextWrapping = TextWrapping.Wrap, FontSize = 12, Foreground = Brushes.Firebrick };
    private int _selected;
    private int _armedKind = -1;
    private DateTime _armedUntil;
    private string _notice = "";

    public Palette(EngineLink link)
    {
        _link = link;
        Width = 190;

        var stack = new StackPanel { Margin = new Thickness(10, 0, 10, 10), Spacing = 2 };
        stack.Children.Add(Ui.Heading("Fighters (keys 1-8)"));
        stack.Children.Add(_fighters);
        stack.Children.Add(_problem);
        stack.Children.Add(Ui.Button("Import character…", () => PickFolder("Choose a character folder", "import"),
            "A folder with character.json and sprite.png. Importing again updates it."));
        stack.Children.Add(Ui.Button("New character files…", () => PickFolder("Where should the starter folder go?", "example"),
            "Writes an example character you can edit"));
        _remove = Ui.Button("Remove this character", Remove, "Your own folder and what it learned are kept");
        _remove.IsVisible = false;
        stack.Children.Add(_remove);

        var swatches = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 4 };
        for (var i = 0; i < SideColors.Length; i++)
        {
            var side = i;
            var button = new Button
            {
                Width = 38,
                Height = 30,
                Content = new Border { Width = 18, Height = 18, Background = new SolidColorBrush(SideColors[i].Color) },
                HorizontalContentAlignment = HorizontalAlignment.Center,
                Padding = new Thickness(0),
            };
            AutomationProperties.SetName(button, SideColors[i].Name + " side");
            ToolTip.SetTip(button, SideColors[i].Name);
            button.Click += (_, _) => _link.Send("side", ("side", side));
            _sides.Add(button);
            swatches.Children.Add(button);
        }

        _sidePanel.Children.Add(Ui.Heading("Side"));
        _sidePanel.Children.Add(swatches);
        stack.Children.Add(_sidePanel);

        stack.Children.Add(Ui.Heading("Tools"));
        foreach (var (tool, label, help) in new[]
        {
            ("fighter", "Place fighters", "Click or drag on the map"),
            ("wall", "Paint walls", "Drag to build a wall"),
            ("water", "Paint water", "Water cannot be walked through"),
            ("erase", "Erase", "Removes fighters, walls, water and buildings"),
        })
        {
            var name = tool;
            var button = Ui.Button(label, () => _link.Send("tool", ("tool", name)), help);
            _tools[tool] = button;
            stack.Children.Add(button);
        }

        stack.Children.Add(Ui.Heading("Buildings"));
        stack.Children.Add(_buildings);
        stack.Children.Add(new TextBlock
        {
            Text = "Right-drag moves the view.\nScroll zooms.",
            Opacity = 0.6,
            FontSize = 11,
            Margin = new Thickness(0, 10, 0, 0),
        });
        Content = stack;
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
            _fighters.Children.Add(Ui.Button("", () => _link.Send("select", ("kind", kind))));
        }

        var tool = state.Text("tool");
        var selected = state.GetProperty("kind").GetInt32();
        var index = 0;
        foreach (var type in types.EnumerateArray())
        {
            var button = (Button)_fighters.Children[index];
            var count = type.GetProperty("count").GetInt32();
            var generation = type.TryGetProperty("generation", out var g) ? g.GetInt32() : 0;
            var broken = type.GetProperty("problem").ValueKind == JsonValueKind.String;
            var text = (broken ? "⚠ " : "") + type.Text("name") + (count > 0 ? $"  ×{count}" : "") + (generation > 0 ? $"  · gen {generation}" : "");
            if (!Equals(button.Content, text)) button.Content = text;
            Ui.Select(button, tool == "fighter" && index == selected);
            index++;
        }

        _selected = selected;
        var current = types[selected];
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
    private readonly TextBlock _status = new() { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(8, 0) };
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

        var row = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 6 };
        row.Children.AddRange([_mode, _map, _start, _pause, _speed, _mute, clear, _browser, _open, _status]);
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
        _status.Text = _link.RecentError is { Length: > 0 } error ? error : score;
    }
}

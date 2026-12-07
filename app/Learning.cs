using System.Globalization;
using System.Text.Json;
using System.Text.Json.Nodes;
using Avalonia;
using Avalonia.Automation;
using Avalonia.Controls;
using Avalonia.Layout;
using Avalonia.Media;

namespace EpochBrawl;

/// <summary>Right panel: how the fighters learn, and what the selected one has learned.</summary>
internal sealed class LearningPanel : ScrollViewer
{
    private static readonly (string Key, string Label, string Left, string Right)[] Sliders =
    [
        ("aggression", "Temper", "careful", "reckless"),
        ("teamwork", "Loyalty", "loner", "team player"),
        ("speed", "Learning pace", "steady", "fast"),
    ];

    private static readonly (string Key, string Label, double Min, double Max, double Step, string Format)[] Advanced =
    [
        ("learning_rate", "Learning rate", 0.00001, 0.01, 0.0001, "0.00000"),
        ("discount", "Foresight (gamma)", 0.5, 0.999, 0.005, "0.000"),
        ("smoothing", "GAE lambda", 0.5, 1, 0.01, "0.00"),
        ("clip", "Clip range", 0.05, 0.5, 0.01, "0.00"),
        ("exploration", "Exploration", 0, 0.1, 0.002, "0.000"),
        ("epochs", "Passes per update", 1, 10, 1, "0"),
        ("batch", "Experience per update", 256, 16384, 256, "0"),
        ("reward_damage", "Reward: damage", 0, 5, 0.1, "0.00"),
        ("reward_hurt", "Penalty: hurt", 0, 5, 0.1, "0.00"),
        ("reward_kill", "Reward: kill", 0, 5, 0.1, "0.00"),
        ("reward_death", "Penalty: death", 0, 5, 0.1, "0.00"),
        ("reward_heal", "Reward: healing", 0, 5, 0.1, "0.00"),
        ("reward_win", "Reward: winning", 0, 5, 0.1, "0.00"),
        ("reward_closing", "Reward: closing in", 0, 0.1, 0.005, "0.000"),
    ];

    private readonly EngineLink _link;
    private readonly CheckBox _training = new() { Content = "Fighters learn" };
    private readonly TextBlock _battles = new() { Opacity = 0.7, FontSize = 12 };
    private readonly Slider _threads = new() { Minimum = 1, Maximum = 1, TickFrequency = 1, IsSnapToTickEnabled = true };
    private readonly TextBlock _threadsLabel = new();
    private readonly Dictionary<string, Slider> _sliders = [];
    private readonly Dictionary<string, NumericUpDown> _numbers = [];
    private readonly TextBlock _selected = new() { TextWrapping = TextWrapping.Wrap };
    private readonly Button _reset;
    private readonly Button _resetAll;
    private Button? _armed;
    private DateTime _armedUntil;
    private int _kind;
    private bool _updating;

    public LearningPanel(EngineLink link)
    {
        _link = link;
        Width = 240;
        var stack = new StackPanel { Margin = new Thickness(10, 0, 14, 10), Spacing = 4 };

        stack.Children.Add(Ui.Heading("Learning"));
        _training.IsCheckedChanged += (_, _) =>
        {
            if (!_updating) _link.Send("training", ("on", _training.IsChecked == true));
        };
        stack.Children.Add(_training);
        stack.Children.Add(_battles);
        stack.Children.Add(_threadsLabel);
        AutomationProperties.SetName(_threads, "Processor cores used for practice");
        _threads.ValueChanged += (_, e) =>
        {
            if (!_updating) _link.Send("threads", ("count", (int)Math.Round(e.NewValue)));
        };
        stack.Children.Add(_threads);

        foreach (var (key, label, left, right) in Sliders)
        {
            var slider = new Slider { Minimum = 0, Maximum = 1, SmallChange = 0.05, LargeChange = 0.1 };
            AutomationProperties.SetName(slider, $"{label}: {left} to {right}");
            var name = key;
            slider.ValueChanged += (_, e) => Tune(name, Math.Round(e.NewValue, 2));
            _sliders[key] = slider;
            stack.Children.Add(new TextBlock { Text = label, Margin = new Thickness(0, 6, 0, 0) });
            stack.Children.Add(slider);
            var ends = new Grid { ColumnDefinitions = new ColumnDefinitions("*,*"), Margin = new Thickness(0, -8, 0, 0) };
            var low = new TextBlock { Text = left, FontSize = 11, Opacity = 0.6 };
            var high = new TextBlock { Text = right, FontSize = 11, Opacity = 0.6, HorizontalAlignment = HorizontalAlignment.Right };
            Grid.SetColumn(high, 1);
            ends.Children.AddRange([low, high]);
            stack.Children.Add(ends);
        }

        stack.Children.Add(Ui.Heading("Selected fighter"));
        stack.Children.Add(_selected);
        stack.Children.Add(Ui.Button("Save snapshot", () => Brain("save", _kind), "Keep a copy of what this fighter knows"));
        stack.Children.Add(Ui.Button("Restore snapshot", () => Brain("restore", _kind), "Go back to the saved copy"));
        _reset = Ui.Button("Forget (reset)", () => Confirm(_reset!, () => Brain("reset", _kind)), "Start this fighter's brain again");
        _resetAll = Ui.Button("Reset every fighter", () => Confirm(_resetAll!, () => _link.Send("brain", ("action", "reset"))));
        stack.Children.Add(_reset);
        stack.Children.Add(_resetAll);

        var advanced = new StackPanel { Spacing = 4 };
        foreach (var (key, label, min, max, step, format) in Advanced)
        {
            var number = new NumericUpDown
            {
                Minimum = (decimal)min,
                Maximum = (decimal)max,
                Increment = (decimal)step,
                FormatString = format,
                NumberFormat = CultureInfo.InvariantCulture.NumberFormat,
            };
            AutomationProperties.SetName(number, label);
            var name = key;
            number.ValueChanged += (_, e) =>
            {
                if (e.NewValue is { } v) Tune(name, name is "epochs" or "batch" ? JsonValue.Create((int)v) : JsonValue.Create((double)v));
            };
            _numbers[key] = number;
            advanced.Children.Add(new TextBlock { Text = label, FontSize = 12 });
            advanced.Children.Add(number);
        }

        advanced.Children.Add(Ui.Button("Back to default settings", () => _link.Send("tune_defaults")));
        stack.Children.Add(new Expander
        {
            Header = "Advanced",
            Content = advanced,
            HorizontalAlignment = HorizontalAlignment.Stretch,
            Margin = new Thickness(0, 10, 0, 0),
        });
        Content = stack;
    }

    private void Tune(string key, JsonNode? value)
    {
        if (!_updating) _link.Send("tune", ("settings", new JsonObject { [key] = value }));
    }

    private void Brain(string action, int kind) => _link.Send("brain", ("action", action), ("kind", kind));

    /// <summary>Anything that throws learning away takes a second press.</summary>
    private void Confirm(Button button, Action action)
    {
        if (_armed == button && DateTime.UtcNow < _armedUntil)
        {
            Disarm();
            action();
            return;
        }

        Disarm();
        _armed = button;
        _armedUntil = DateTime.UtcNow.AddSeconds(4);
        button.Tag = button.Content;
        button.Content = "Press again to confirm";
    }

    private void Disarm()
    {
        if (_armed?.Tag is not null) _armed.Content = _armed.Tag;
        _armed = null;
    }

    public void Update(JsonElement state)
    {
        if (_armed is not null && DateTime.UtcNow >= _armedUntil) Disarm();
        var learning = state.GetProperty("learning");
        IsVisible = learning.ValueKind == JsonValueKind.Object;
        if (!IsVisible) return;

        _updating = true;
        _training.IsChecked = learning.GetProperty("training").GetBoolean();
        _battles.Text = $"{learning.GetProperty("battles").GetInt64():N0} practice fights so far";
        _threads.Maximum = learning.GetProperty("max_threads").GetInt32();
        var threads = learning.GetProperty("threads").GetInt32();
        _threads.Value = threads;
        _threadsLabel.Text = $"Processor cores for practice: {threads}";

        var settings = learning.GetProperty("settings");
        foreach (var (key, slider) in _sliders)
        {
            if (!slider.IsKeyboardFocusWithin && !slider.IsPointerOver)
                slider.Value = settings.GetProperty(key).GetDouble();
        }

        foreach (var (key, number) in _numbers)
        {
            // Never overwrite a value while someone is typing it.
            if (!number.IsKeyboardFocusWithin)
                number.Value = Math.Clamp((decimal)settings.GetProperty(key).GetDouble(), number.Minimum, number.Maximum);
        }

        if (_kind != state.GetProperty("kind").GetInt32()) Disarm();
        _kind = state.GetProperty("kind").GetInt32();
        var type = state.GetProperty("types")[_kind];
        var skill = type.GetProperty("skill") is { ValueKind: JsonValueKind.Number } s
            ? $"{s.GetDouble():+0.00;-0.00;0.00} against the scripted opponent\n(above 0 means it does better)"
            : "not measured yet";
        _selected.Text = $"{type.Text("name")}: generation {type.GetProperty("generation").GetInt64()}\nSkill: {skill}";
        _updating = false;
    }
}

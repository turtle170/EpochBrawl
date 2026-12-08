using System.Text.Json;
using Avalonia;
using Avalonia.Controls;
using Avalonia.Input;
using Avalonia.Layout;
using Avalonia.Media;
using Avalonia.Platform;
using Avalonia.Threading;

namespace EpochBrawl;

internal sealed class MainWindow : Window
{
    public GameView View { get; }

    private readonly EngineLink _link;
    private readonly Palette _palette;
    private readonly TopBar _top;
    private readonly LearningPanel _learning;
    private readonly Border _hints = new()
    {
        Background = new SolidColorBrush(Color.FromArgb(225, 24, 26, 36)),
        CornerRadius = new CornerRadius(10),
        Padding = new Thickness(22, 16),
        HorizontalAlignment = HorizontalAlignment.Center,
        VerticalAlignment = VerticalAlignment.Center,
        MaxWidth = 420,
        IsHitTestVisible = false,
        Child = new TextBlock { TextWrapping = TextWrapping.Wrap, Foreground = Brushes.White, LineHeight = 24 },
    };

    /// <summary>Set once anyone has been placed; the hints are for the first time only.</summary>
    private bool _started;

    private readonly DispatcherTimer _timer = new() { Interval = TimeSpan.FromMilliseconds(200) };

    public MainWindow(Native.Engine engine)
    {
        Title = "EpochBrawl";
        Icon = new WindowIcon(AssetLoader.Open(new Uri("avares://EpochBrawl/icon.ico")));
        Width = 1360;
        Height = 860;
        MinWidth = 960;
        MinHeight = 560;
        _link = new EngineLink(engine);
        View = new GameView(engine);
        _palette = new Palette(_link);
        _top = new TopBar(_link);
        _learning = new LearningPanel(_link);

        _top.Learning.IsCheckedChanged += (_, _) =>
        {
            _learning.Wanted = _top.Learning.IsChecked == true;
            Refresh();
        };

        // The hints lie over the battlefield and let clicks through to it.
        var field = new Grid();
        field.Children.Add(View);
        field.Children.Add(_hints);

        var dock = new DockPanel();
        DockPanel.SetDock(_top, Dock.Top);
        DockPanel.SetDock(_top.Status, Dock.Bottom);
        DockPanel.SetDock(_palette, Dock.Left);
        DockPanel.SetDock(_learning, Dock.Right);
        dock.Children.Add(_top);
        dock.Children.Add(_palette);
        dock.Children.Add(_learning);
        dock.Children.Add(_top.Status);
        dock.Children.Add(field);
        Content = dock;

        _timer.Tick += (_, _) => Refresh();
        _timer.Start();
        Closed += (_, _) => _timer.Stop();
        Refresh();
    }

    private void Refresh()
    {
        var json = _link.Engine.State();
        if (json.Length == 0) return;
        using var state = JsonDocument.Parse(json);
        _palette.Update(state.RootElement);
        _top.Update(state.RootElement);
        _learning.Update(state.RootElement);
        UpdateHints(state.RootElement);
    }

    private void UpdateHints(JsonElement state)
    {
        _started |= state.GetProperty("sides").EnumerateArray().Any(n => n.GetInt32() > 0);
        _hints.IsVisible = !_started;
        if (_started) return;
        var battle = state.Text("mode") == "team"
            ? "2. Click the left half for one team and the right half for the other.\n3. Press Start."
            : "2. Click the battlefield to place it. Drag to place more.\n3. Pick another side colour and place their enemies.";
        ((TextBlock)_hints.Child!).Text = "1. Pick a fighter on the left; its moves are shown below the list.\n" + battle
            + "\nThey learn as they fight, and practise in the background.";
    }

    protected override void OnKeyDown(KeyEventArgs e)
    {
        base.OnKeyDown(e);
        // Typing in a field must not trigger shortcuts.
        if (e.Handled || FocusManager?.GetFocusedElement() is TextBox || e.KeyModifiers != KeyModifiers.None) return;
        if (e.Key is Key.P or Key.Space)
            _top.TogglePause();
        else if (e.Key == Key.L)
            _top.Learning.IsChecked = _top.Learning.IsChecked != true;
        else if (e.Key is >= Key.D1 and <= Key.D8)
            _link.Send("select", ("kind", e.Key - Key.D1));
        else
            return;
        e.Handled = true;
        Refresh();
    }
}

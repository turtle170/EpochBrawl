using System.Text.Json;
using Avalonia.Controls;
using Avalonia.Input;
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

        var dock = new DockPanel();
        DockPanel.SetDock(_top, Dock.Top);
        DockPanel.SetDock(_palette, Dock.Left);
        DockPanel.SetDock(_learning, Dock.Right);
        dock.Children.Add(_top);
        dock.Children.Add(_palette);
        dock.Children.Add(_learning);
        dock.Children.Add(View);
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
    }

    protected override void OnKeyDown(KeyEventArgs e)
    {
        base.OnKeyDown(e);
        // Typing in a field must not trigger shortcuts.
        if (e.Handled || FocusManager?.GetFocusedElement() is TextBox || e.KeyModifiers != KeyModifiers.None) return;
        if (e.Key is Key.P or Key.Space)
            _top.TogglePause();
        else if (e.Key is >= Key.D1 and <= Key.D8)
            _link.Send("select", ("kind", e.Key - Key.D1));
        else
            return;
        e.Handled = true;
        Refresh();
    }
}

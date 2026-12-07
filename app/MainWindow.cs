using Avalonia.Controls;

namespace EpochBrawl;

internal sealed class MainWindow : Window
{
    public GameView View { get; }

    public MainWindow(Native.Engine engine)
    {
        Title = "EpochBrawl";
        Width = 1280;
        Height = 800;
        MinWidth = 640;
        MinHeight = 400;
        View = new GameView(engine);
        Content = View;
    }
}

using System.Diagnostics;
using Avalonia;
using Avalonia.Controls;
using Avalonia.Controls.ApplicationLifetimes;
using Avalonia.Themes.Fluent;
using Avalonia.Threading;

namespace EpochBrawl;

internal static class Program
{
    /// <summary>Frames to run before printing a report and exiting; 0 for normal use.</summary>
    public static int SelfTestFrames;
    /// <summary>Run the self-test with training unleashed.</summary>
    public static bool SelfTestUnleashed;

    [STAThread]
    public static int Main(string[] args)
    {
        var index = Array.IndexOf(args, "--selftest");
        if (index >= 0)
            SelfTestFrames = args.Length > index + 1 && int.TryParse(args[index + 1], out var n) ? n : 120;
        SelfTestUnleashed = index >= 0 && args.Contains("--unleashed");
        return AppBuilder.Configure<App>().UsePlatformDetect().StartWithClassicDesktopLifetime(args);
    }
}

internal sealed class App : Application
{
    public override void Initialize()
    {
        Name = "EpochBrawl";
        Styles.Add(new FluentTheme());
        // Without a menu of its own, macOS shows "About Avalonia".
        var about = new NativeMenuItem("About EpochBrawl");
        about.Click += (_, _) => new Window
        {
            Title = "About EpochBrawl",
            Width = 420,
            Height = 130,
            CanResize = false,
            Content = new TextBlock
            {
                Text = "Code: Apache-2.0. Assets: all rights reserved.\nWhat you create is yours.",
                TextWrapping = Avalonia.Media.TextWrapping.Wrap,
                Margin = new Thickness(24),
            },
        }.Show();
        var menu = new NativeMenu();
        menu.Add(about);
        NativeMenu.SetMenu(this, menu);
    }

    public override void OnFrameworkInitializationCompleted()
    {
        if (ApplicationLifetime is IClassicDesktopStyleApplicationLifetime desktop)
        {
            Native.Engine engine;
            try
            {
                engine = Native.Engine.Create();
            }
            catch (InvalidOperationException ex)
            {
                Console.Error.WriteLine(ex.Message);
                desktop.MainWindow = new Window
                {
                    Title = "EpochBrawl",
                    Width = 520,
                    Height = 160,
                    Content = new TextBlock { Text = ex.Message, TextWrapping = Avalonia.Media.TextWrapping.Wrap, Margin = new Thickness(24) },
                };
                return;
            }

            var window = new MainWindow(engine);
            desktop.MainWindow = window;
            desktop.Exit += (_, _) => engine.Dispose();
            if (Program.SelfTestUnleashed) engine.Command("""{"cmd":"unleash","on":true}""");
            if (Program.SelfTestFrames > 0) RunSelfTest(desktop, window.View);
        }

        base.OnFrameworkInitializationCompleted();
    }

    private static void RunSelfTest(IClassicDesktopStyleApplicationLifetime desktop, GameView view)
    {
        var done = false;
        long first = 0;
        var firstFrame = 0;
        view.Frame += () =>
        {
            if (first == 0) (first, firstFrame) = (Stopwatch.GetTimestamp(), view.Frames);
            if (done || view.Frames < Program.SelfTestFrames) return;
            done = true;
            Console.WriteLine($"selftest path={(view.SharedTexture ? "shared-texture" : "copied-frames")} " +
                              $"frames={view.Frames} work_ms={view.WorkMilliseconds / view.Frames:F2} " +
                              $"fps={(view.Frames - firstFrame) / Stopwatch.GetElapsedTime(first).TotalSeconds:F0}" +
                              (Program.SelfTestUnleashed ? " unleashed" : ""));
            Dispatcher.UIThread.Post(() => desktop.Shutdown(0));
        };
        DispatcherTimer.RunOnce(() =>
        {
            if (done) return;
            Console.WriteLine($"selftest FAILED: only {view.Frames} frames");
            desktop.Shutdown(1);
        }, TimeSpan.FromSeconds(60));
    }
}

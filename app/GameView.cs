using System.Diagnostics;
using System.Globalization;
using Avalonia;
using Avalonia.Controls;
using Avalonia.Input;
using Avalonia.Media;
using Avalonia.Media.Imaging;
using Avalonia.Platform;
using Avalonia.Rendering.Composition;

namespace EpochBrawl;

/// <summary>
/// Shows the engine's frames. Uses a GPU texture shared with the compositor, and falls back to copied
/// pixels when the compositor cannot import one.
/// </summary>
internal sealed class GameView : Control
{
    private readonly Native.Engine _engine;
    private readonly Stopwatch _clock = Stopwatch.StartNew();
    private readonly Dictionary<IntPtr, (ICompositionImportedGpuImage Image, ICompositionImportedGpuSemaphore Ready)> _imports = new();

    private Compositor? _compositor;
    private ICompositionGpuInterop? _interop;
    private CompositionDrawingSurface? _surface;
    private CompositionSurfaceVisual? _visual;
    private WriteableBitmap? _bitmap;
    private uint _generation;
    private TimeSpan _last;
    private bool _running;
    private Task _pending = Task.CompletedTask;
    private PixelSize _size;

    public GameView(Native.Engine engine)
    {
        _engine = engine;
        ClipToBounds = true;
        Focusable = true;
    }

    public bool SharedTexture => _interop is not null;
    public int Frames { get; private set; }
    public double WorkMilliseconds { get; private set; }
    public event Action? Frame;

    protected override async void OnAttachedToVisualTree(VisualTreeAttachmentEventArgs e)
    {
        base.OnAttachedToVisualTree(e);
        var element = ElementComposition.GetElementVisual(this)!;
        _compositor = element.Compositor;
        _running = true;
        try
        {
            // EPOCHBRAWL_COPY_FRAMES=1 forces the fallback, for broken drivers and for testing it.
            var copy = Environment.GetEnvironmentVariable("EPOCHBRAWL_COPY_FRAMES") == "1";
            var interop = copy ? null : await _compositor.TryGetCompositionGpuInterop();
            if (interop is not null
                && interop.SupportedImageHandleTypes.Contains(KnownPlatformGraphicsExternalImageHandleTypes.IOSurfaceRef)
                && interop.SupportedSemaphoreTypes.Contains(KnownPlatformGraphicsExternalSemaphoreHandleTypes.MetalSharedEvent))
            {
                _interop = interop;
                _surface = _compositor.CreateDrawingSurface();
                _visual = _compositor.CreateSurfaceVisual();
                _visual.Surface = _surface;
                ElementComposition.SetElementChildVisual(this, _visual);
            }
            else
            {
                Console.Error.WriteLine("Shared GPU textures are unavailable here; copying frames instead.");
            }
        }
        catch (Exception ex)
        {
            Console.Error.WriteLine($"Shared GPU textures failed ({ex.Message}); copying frames instead.");
        }

        RequestFrame();
    }

    protected override void OnDetachedFromVisualTree(VisualTreeAttachmentEventArgs e)
    {
        _running = false;
        base.OnDetachedFromVisualTree(e);
    }

    private void RequestFrame()
    {
        if (_running) _compositor?.RequestCompositionUpdate(Tick);
    }

    private void Tick()
    {
        if (!_running) return;
        // Never draw into a buffer the compositor may still be reading.
        if (!_pending.IsCompleted)
        {
            RequestFrame();
            return;
        }

        if (_pending.IsFaulted) DropSharing(_pending.Exception!.GetBaseException().Message);

        var now = _clock.Elapsed;
        var dt = (float)(now - _last).TotalSeconds;
        _last = now;

        var scaling = TopLevel.GetTopLevel(this)?.RenderScaling ?? 1;
        var size = new PixelSize(Math.Max(1, (int)(Bounds.Width * scaling)), Math.Max(1, (int)(Bounds.Height * scaling)));
        if (size != _size)
        {
            _size = size;
            _engine.Resize((uint)size.Width, (uint)size.Height);
        }

        var work = Stopwatch.StartNew();
        if (_interop is not null) DrawShared(dt);
        else DrawCopied(dt);
        WorkMilliseconds += work.Elapsed.TotalMilliseconds;
        Frames++;
        Frame?.Invoke();
        RequestFrame();
    }

    private void DrawShared(float dt)
    {
        if (!_engine.FrameShared(dt, out var frame))
        {
            DropSharing(_engine.LastError());
            return;
        }

        try
        {
            if (frame.Generation != _generation)
            {
                ReleaseImports();
                _generation = frame.Generation;
            }

            if (!_imports.TryGetValue(frame.Surface, out var import))
            {
                var image = _interop!.ImportImage(
                    new PlatformHandle(frame.Surface, KnownPlatformGraphicsExternalImageHandleTypes.IOSurfaceRef),
                    new PlatformGraphicsExternalImageProperties
                    {
                        Width = (int)frame.Width,
                        Height = (int)frame.Height,
                        Format = PlatformGraphicsExternalImageFormat.B8G8R8A8UNorm,
                        // The engine writes the first row at the top; without this the picture is upside down.
                        TopLeftOrigin = true,
                    });
                var ready = _interop.ImportSemaphore(
                    new PlatformHandle(frame.Event, KnownPlatformGraphicsExternalSemaphoreHandleTypes.MetalSharedEvent));
                _imports[frame.Surface] = import = (image, ready);
            }

            _visual!.Size = new Vector(Bounds.Width, Bounds.Height);
            _pending = _surface!.UpdateWithTimelineSemaphoresAsync(import.Image, import.Ready, frame.Value, import.Ready, frame.Value + 1);
        }
        catch (Exception ex)
        {
            DropSharing(ex.Message);
        }
    }

    private void DropSharing(string reason)
    {
        Console.Error.WriteLine($"Shared texture stopped working ({reason}); copying frames instead.");
        ReleaseImports();
        _interop = null;
        _pending = Task.CompletedTask;
        ElementComposition.SetElementChildVisual(this, null);
    }

    private void ReleaseImports()
    {
        foreach (var (image, ready) in _imports.Values)
        {
            _ = image.DisposeAsync();
            _ = ready.DisposeAsync();
        }

        _imports.Clear();
    }

    private void DrawCopied(float dt)
    {
        if (_bitmap is null || _bitmap.PixelSize != _size)
        {
            _bitmap?.Dispose();
            _bitmap = new WriteableBitmap(_size, new Vector(96, 96), PixelFormat.Bgra8888, AlphaFormat.Opaque);
        }

        using (var locked = _bitmap.Lock())
        {
            // shortcut: assumes rows are tightly packed, copy row by row if a platform pads them.
            _engine.FrameBgra(dt, locked.Address, locked.RowBytes * locked.Size.Height);
        }

        InvalidateVisual();
    }

    public override void Render(DrawingContext context)
    {
        // A transparent fill keeps the control hit-testable above the composition visual.
        context.FillRectangle(Brushes.Transparent, new Rect(Bounds.Size));
        if (_interop is null && _bitmap is not null) context.DrawImage(_bitmap, new Rect(Bounds.Size));
    }

    private void SendPointer(PointerEventArgs e, string phase)
    {
        var scaling = TopLevel.GetTopLevel(this)?.RenderScaling ?? 1;
        var point = e.GetPosition(this);
        var right = e.GetCurrentPoint(this).Properties.IsRightButtonPressed;
        _engine.Command(string.Create(CultureInfo.InvariantCulture,
            $"{{\"cmd\":\"pointer\",\"phase\":\"{phase}\",\"x\":{point.X * scaling:F1},\"y\":{point.Y * scaling:F1},\"right\":{(right ? "true" : "false")}}}"));
    }

    protected override void OnPointerPressed(PointerPressedEventArgs e)
    {
        base.OnPointerPressed(e);
        Focus();
        SendPointer(e, "down");
    }

    protected override void OnPointerMoved(PointerEventArgs e)
    {
        base.OnPointerMoved(e);
        SendPointer(e, "move");
    }

    protected override void OnPointerReleased(PointerReleasedEventArgs e)
    {
        base.OnPointerReleased(e);
        SendPointer(e, "up");
    }

    protected override void OnPointerWheelChanged(PointerWheelEventArgs e)
    {
        base.OnPointerWheelChanged(e);
        _engine.Command(string.Create(CultureInfo.InvariantCulture, $"{{\"cmd\":\"zoom\",\"delta\":{e.Delta.Y:F3}}}"));
    }
}

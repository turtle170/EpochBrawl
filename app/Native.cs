using System.Runtime.InteropServices;
using System.Text;

namespace EpochBrawl;

[StructLayout(LayoutKind.Sequential)]
internal struct SharedFrame
{
    public IntPtr Surface;
    public IntPtr Event;
    public ulong Value;
    public uint Width;
    public uint Height;
    public uint Index;
    public uint Generation;
}

internal static unsafe partial class Native
{
    private const string Lib = "epoch_engine";

    [LibraryImport(Lib)] private static partial IntPtr eb_create();
    [LibraryImport(Lib)] private static partial void eb_destroy(IntPtr engine);
    [LibraryImport(Lib)] private static partial int eb_resize(IntPtr engine, uint width, uint height);
    [LibraryImport(Lib)] private static partial int eb_frame_shared(IntPtr engine, float dt, SharedFrame* frame);
    [LibraryImport(Lib)] private static partial int eb_frame_bgra(IntPtr engine, float dt, byte* data, nuint length);
    [LibraryImport(Lib)] private static partial int eb_command(IntPtr engine, byte* json, nuint length);
    [LibraryImport(Lib)] private static partial int eb_state(IntPtr engine, byte* data, nuint length);
    [LibraryImport(Lib)] private static partial int eb_last_error(IntPtr engine, byte* data, nuint length);

    /// <summary>Owns one engine. All calls must come from one thread (the UI thread).</summary>
    internal sealed class Engine : IDisposable
    {
        private IntPtr _handle;
        private byte[] _buffer = new byte[64 * 1024];

        private Engine(IntPtr handle) => _handle = handle;

        public static Engine Create()
        {
            IntPtr handle;
            try
            {
                handle = eb_create();
            }
            catch (DllNotFoundException)
            {
                throw new InvalidOperationException(
                    "The EpochBrawl engine library is missing. Reinstall the app, or run `cargo build --release` before building from source.");
            }

            return handle == IntPtr.Zero
                ? throw new InvalidOperationException("The engine could not start. A GPU with Metal or Direct3D 12 is required.")
                : new Engine(handle);
        }

        public bool Alive => _handle != IntPtr.Zero;

        public bool Resize(uint width, uint height) => Alive && eb_resize(_handle, width, height) == 0;

        public bool FrameShared(float dt, out SharedFrame frame)
        {
            SharedFrame result = default;
            var ok = Alive && eb_frame_shared(_handle, dt, &result) == 0;
            frame = result;
            return ok;
        }

        public bool FrameBgra(float dt, IntPtr pixels, int length) =>
            Alive && eb_frame_bgra(_handle, dt, (byte*)pixels, (nuint)length) == 0;

        public bool Command(string json)
        {
            var bytes = Encoding.UTF8.GetBytes(json);
            fixed (byte* p = bytes)
            {
                return Alive && eb_command(_handle, p, (nuint)bytes.Length) == 0;
            }
        }

        public string State() => Read(&eb_state);

        public string LastError() => Read(&eb_last_error);

        private string Read(delegate*<IntPtr, byte*, nuint, int> source)
        {
            while (Alive)
            {
                int length;
                fixed (byte* p = _buffer)
                {
                    length = source(_handle, p, (nuint)_buffer.Length);
                }

                if (length < 0) break;
                if (length <= _buffer.Length) return Encoding.UTF8.GetString(_buffer, 0, length);
                _buffer = new byte[length * 2];
            }

            return "";
        }

        public void Dispose()
        {
            if (!Alive) return;
            eb_destroy(_handle);
            _handle = IntPtr.Zero;
        }
    }
}

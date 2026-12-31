using System.Runtime.InteropServices;

namespace PiPupDesktop;

/// <summary>The Win32 calls the app needs, as Windows declares them.</summary>
internal static class Native
{
    public const int GWL_STYLE = -16, GWL_EXSTYLE = -20;
    public const long WS_POPUP = 0x80000000, WS_FRAMES = 0x00CF0000;
    public const long WS_EX_TOPMOST = 0x8, WS_EX_TRANSPARENT = 0x20, WS_EX_TOOLWINDOW = 0x80, WS_EX_LAYERED = 0x80000, WS_EX_NOACTIVATE = 0x08000000,
        WS_EX_EDGES = 0x00020301;
    public const uint SWP_NOSIZE = 1, SWP_NOMOVE = 2, SWP_NOZORDER = 4, SWP_NOACTIVATE = 0x10, SWP_FRAMECHANGED = 0x20;
    public const int DWMWA_CLOAK = 13, DWMWA_CORNERS = 33, DWMWA_BORDER_COLOR = 34;

    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; public readonly int Width => Right - Left; public readonly int Height => Bottom - Top; }
    [StructLayout(LayoutKind.Sequential)] public struct Point { public int X, Y; }
    [StructLayout(LayoutKind.Sequential)] public struct BlurBehind { public int Flags, Enable; public nint Region; public int Maximized; }
    [StructLayout(LayoutKind.Sequential)] public struct QueueOptions { public int Size, Thread, Apartment; }
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    public struct MonitorInfo
    {
        public int Size; public Rect Monitor, Work; public uint Flags;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string Device;
    }
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    public struct DisplayDevice
    {
        public int Size;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string Name;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] public string Text;
        public uint Flags;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] public string Id;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] public string Key;
    }
    [StructLayout(LayoutKind.Sequential)]
    public struct PointerInfo
    {
        public uint Type, Id, Frame, Flags; public nint Source, Target; public Point Pixel, Himetric, PixelRaw, HimetricRaw;
        public uint Time, History; public int Input; public uint Keys; public ulong Performance; public int Button;
    }
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    public struct WindowClass
    {
        public uint Style; public nint Proc; public int ClassExtra, WindowExtra; public nint Instance, Icon, Cursor, Background;
        public string? Menu; public string Name;
    }
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    public struct NotifyIcon
    {
        public int Size; public nint Window; public uint Id, Flags, Message; public nint Icon;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] public string Tip;
        public uint State, StateMask;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 256)] public string Info;
        public uint Version;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 64)] public string InfoTitle;
        public uint InfoFlags; public Guid Guid; public nint BalloonIcon;
    }
    /// <summary>A mouse event for SendInput, on 64-bit Windows.</summary>
    [StructLayout(LayoutKind.Sequential)] public struct MouseInput { public int Type, Pad, Dx, Dy; public uint Data, Flags, Time; public nint Extra; }

    public delegate nint WindowProc(nint window, uint message, nint w, nint l);
    public delegate nint SubclassProc(nint window, uint message, nint w, nint l, nint id, nint data);
    public delegate bool MonitorProc(nint monitor, nint dc, nint rect, nint data);

    [DllImport("user32", EntryPoint = "GetWindowLongPtrW")] public static extern long GetWindowLong(nint window, int index);
    [DllImport("user32", EntryPoint = "SetWindowLongPtrW")] public static extern long SetWindowLong(nint window, int index, long value);
    [DllImport("user32")] public static extern bool SetWindowPos(nint window, nint after, int x, int y, int width, int height, uint flags);
    [DllImport("user32")] public static extern bool GetWindowRect(nint window, out Rect rect);
    [DllImport("user32")] public static extern bool GetClientRect(nint window, out Rect rect);
    [DllImport("user32")] public static extern int FillRect(nint dc, ref Rect rect, nint brush);
    [DllImport("user32")] public static extern bool SetLayeredWindowAttributes(nint window, uint key, byte alpha, uint flags);
    [DllImport("user32")] public static extern bool GetCursorPos(out Point point);
    [DllImport("user32")] public static extern nint GetForegroundWindow();
    [DllImport("user32")] public static extern bool SetForegroundWindow(nint window);
    [DllImport("user32")] public static extern uint SendInput(uint count, MouseInput[] inputs, int size);
    [DllImport("user32", CharSet = CharSet.Unicode)] public static extern bool SystemParametersInfoW(uint action, uint param, out int value, uint flags);

    [DllImport("user32")] public static extern bool EnumDisplayMonitors(nint dc, nint clip, MonitorProc proc, nint data);
    [DllImport("user32", CharSet = CharSet.Unicode)] public static extern bool GetMonitorInfoW(nint monitor, ref MonitorInfo info);
    [DllImport("user32", CharSet = CharSet.Unicode)] public static extern bool EnumDisplayDevicesW(string device, uint index, ref DisplayDevice info, uint flags);
    [DllImport("shcore")] public static extern int GetDpiForMonitor(nint monitor, int type, out uint x, out uint y);

    [DllImport("user32", CharSet = CharSet.Unicode)] public static extern ushort RegisterClassW(ref WindowClass info);
    [DllImport("user32", CharSet = CharSet.Unicode)]
    public static extern nint CreateWindowExW(uint exStyle, string name, string title, uint style, int x, int y, int width, int height, nint parent, nint menu, nint instance, nint param);
    [DllImport("user32")] public static extern nint DefWindowProcW(nint window, uint message, nint w, nint l);
    [DllImport("user32")] public static extern bool PostMessageW(nint window, uint message, nint w, nint l);
    [DllImport("user32", CharSet = CharSet.Unicode)] public static extern uint RegisterWindowMessageW(string name);
    [DllImport("user32")] public static extern bool RegisterHotKey(nint window, int id, uint modifiers, uint key);
    [DllImport("user32")] public static extern bool UnregisterHotKey(nint window, int id);
    [DllImport("user32")] public static extern nint RegisterPowerSettingNotification(nint window, in Guid setting, uint flags);
    [DllImport("wtsapi32")] public static extern bool WTSRegisterSessionNotification(nint window, uint flags);
    [DllImport("kernel32")] public static extern uint SetThreadExecutionState(uint flags);
    [DllImport("kernel32", CharSet = CharSet.Unicode)] public static extern nint GetModuleHandleW(string? name);

    [DllImport("shell32", CharSet = CharSet.Unicode)] public static extern bool Shell_NotifyIconW(uint message, ref NotifyIcon icon);
    [DllImport("user32", CharSet = CharSet.Unicode)] public static extern nint LoadImageW(nint instance, string name, uint type, int width, int height, uint flags);
    [DllImport("user32")] public static extern int GetSystemMetricsForDpi(int index, uint dpi);
    [DllImport("user32")] public static extern uint GetDpiForSystem();
    [DllImport("user32")] public static extern nint CreatePopupMenu();
    [DllImport("user32", CharSet = CharSet.Unicode)] public static extern bool AppendMenuW(nint menu, uint flags, nint id, string? text);
    [DllImport("user32")] public static extern int TrackPopupMenuEx(nint menu, uint flags, int x, int y, nint window, nint area);
    [DllImport("user32")] public static extern bool DestroyMenu(nint menu);
    [DllImport("user32", CharSet = CharSet.Unicode)] public static extern int MessageBoxW(nint owner, string text, string title, uint flags);
    /// <summary>No name, only a number: makes classic menus follow the dark mode setting.</summary>
    [DllImport("uxtheme", EntryPoint = "#135")] public static extern int SetPreferredAppMode(int mode);

    [DllImport("comctl32")] public static extern bool SetWindowSubclass(nint window, SubclassProc proc, nint id, nint data);
    [DllImport("comctl32")] public static extern nint DefSubclassProc(nint window, uint message, nint w, nint l);
    [DllImport("gdi32")] public static extern nint CreateRectRgn(int left, int top, int right, int bottom);
    [DllImport("gdi32")] public static extern bool DeleteObject(nint handle);
    [DllImport("gdi32")] public static extern nint CreateSolidBrush(uint color);
    [DllImport("dwmapi")] public static extern int DwmEnableBlurBehindWindow(nint window, ref BlurBehind blur);
    [DllImport("dwmapi")] public static extern int DwmSetWindowAttribute(nint window, int attribute, ref int value, int size);
    [DllImport("CoreMessaging")] public static extern int CreateDispatcherQueueController(QueueOptions options, out nint controller);

    public static void SetAttribute(nint window, int attribute, int value) => DwmSetWindowAttribute(window, attribute, ref value, 4);

    public static int SystemParameter(uint action) => SystemParametersInfoW(action, 0, out var value, 0) ? value : 0;
}

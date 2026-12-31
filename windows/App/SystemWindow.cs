using System.Runtime.InteropServices;

namespace PiPupDesktop;

/// <summary>An invisible window that Windows sends its news to: tray clicks, hot keys, displays, locking.</summary>
internal sealed class SystemWindow
{
    public nint Handle { get; }
    /// <summary>Message, wParam and lParam.</summary>
    public event Action<uint, nint, nint>? Received;
    private readonly Native.WindowProc proc;  // kept here, because Windows holds a pointer to it

    public SystemWindow()
    {
        proc = (window, message, w, l) =>
        {
            Received?.Invoke(message, w, l);
            return Native.DefWindowProcW(window, message, w, l);
        };
        var type = new Native.WindowClass
        {
            Proc = Marshal.GetFunctionPointerForDelegate(proc), Instance = Native.GetModuleHandleW(null), Name = "PiPup-desktop",
        };
        Native.RegisterClassW(ref type);
        // a message-only window would miss what Windows tells every window
        Handle = Native.CreateWindowExW(0, type.Name, type.Name, 0, 0, 0, 0, 0, 0, 0, type.Instance, 0);
    }
}

/// <summary>
/// Claims the Escape key system-wide, without keyboard focus. While it is claimed no other app sees Escape, so
/// it is only on while there is something to close.
/// </summary>
internal sealed class EscapeKey
{
    private const uint WM_HOTKEY = 0x312, VK_ESCAPE = 0x1B, NoRepeat = 0x4000;
    private readonly SystemWindow window;

    public event Action? Pressed;
    public bool IsClaimed { get; private set; }

    public EscapeKey(SystemWindow window)
    {
        this.window = window;
        window.Received += (message, _, _) => { if (message == WM_HOTKEY) Pressed?.Invoke(); };
    }

    public void Claim(bool wanted)
    {
        if (wanted == IsClaimed) return;
        if (wanted) IsClaimed = Native.RegisterHotKey(window.Handle, 1, NoRepeat, VK_ESCAPE);
        else IsClaimed = !Native.UnregisterHotKey(window.Handle, 1);
    }

#if DEBUG
    /// <summary>What Windows sends for the key.</summary>
    public void SimulatePress() => Native.PostMessageW(window.Handle, WM_HOTKEY, 1, (nint)(VK_ESCAPE << 16));
#endif
}

/// <summary>Whether someone could see a popup: display awake, session unlocked and in front.</summary>
internal sealed class ScreenMonitor
{
    private const uint WM_POWERBROADCAST = 0x218, WM_WTSSESSION_CHANGE = 0x2B1, PBT_POWERSETTINGCHANGE = 0x8013, WM_CLOSE = 0x10,
        SPI_GETSCREENSAVERRUNNING = 0x72, SPI_GETSCREENSAVESECURE = 0x76;
    private static readonly Guid DisplayState = new("6fe69556-704a-47a0-8f24-c28d936fda47");

    private readonly SystemWindow window;
    private bool unlocked = true, inFront = true;

    /// <summary>On, and showing a screen saver.</summary>
    public event Action<bool, bool>? Changed;
    public bool IsDisplayOn { get; private set; } = true;
    public bool IsDreaming { get; private set; }

    public ScreenMonitor(SystemWindow window) => this.window = window;

    public void Start()
    {
        window.Received += Receive;
        Native.RegisterPowerSettingNotification(window.Handle, DisplayState, 0);
        Native.WTSRegisterSessionNotification(window.Handle, 0);
        // Windows does not say when a screen saver starts
        var timer = Microsoft.UI.Dispatching.DispatcherQueue.GetForCurrentThread().CreateTimer();
        timer.Interval = TimeSpan.FromSeconds(5);
        timer.Tick += (_, _) =>
        {
            var now = Native.SystemParameter(SPI_GETSCREENSAVERRUNNING) != 0;
            if (now == IsDreaming) return;
            IsDreaming = now;
            Report();
        };
        timer.Start();
        Report();
    }

    private void Receive(uint message, nint w, nint l)
    {
        if (message == WM_POWERBROADCAST && w == (nint)PBT_POWERSETTINGCHANGE && Marshal.PtrToStructure<Guid>(l) == DisplayState)
            // after the setting's id and size: 0 off, 1 on, 2 dimmed
            IsDisplayOn = Marshal.ReadInt32(l, 20) != 0;
        else if (message == WM_WTSSESSION_CHANGE)
            switch (w)
            {
                case 1 or 3: inFront = true; break;    // connected, at the PC or remotely
                case 2 or 4: inFront = false; break;
                case 7: unlocked = false; break;
                case 8: unlocked = true; break;
                default: return;
            }
        else return;
        Report();
    }

    /// <summary>Ends a running screen saver. It cannot get past a locked screen.</summary>
    public void EndScreenSaver()
    {
        if (!unlocked || Native.SystemParameter(SPI_GETSCREENSAVERRUNNING) == 0 || Native.SystemParameter(SPI_GETSCREENSAVESECURE) != 0) return;
        Native.PostMessageW(Native.GetForegroundWindow(), WM_CLOSE, 0, 0);
    }

    private void Report() => Changed?.Invoke(IsDisplayOn && unlocked && inFront, IsDreaming);
}

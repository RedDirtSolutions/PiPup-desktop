using System.Runtime.InteropServices;

namespace PiPupDesktop;

/// <summary>One line of the tray menu. No action makes it a line that only says something; no text a separator.</summary>
internal sealed record MenuItem(string? Text = null, Action? Action = null, bool IsEnabled = true, IReadOnlyList<MenuItem>? Items = null);

/// <summary>The icon beside the clock.</summary>
internal sealed class TrayIcon
{
    private const uint Clicked = 0x8001, WM_LBUTTONUP = 0x202, WM_CONTEXTMENU = 0x7B, NIN_SELECT = 0x400, NIN_KEYSELECT = 0x401, WM_NULL = 0;
    private readonly SystemWindow window;
    private readonly Func<IEnumerable<MenuItem>> menu;
    private Native.NotifyIcon icon;
    private bool isOpen;

    public TrayIcon(SystemWindow window, Func<IEnumerable<MenuItem>> menu)
    {
        this.window = window;
        this.menu = menu;
        const int allowDark = 1;
        try { Native.SetPreferredAppMode(allowDark); }
        catch (EntryPointNotFoundException) { }  // the menu is light then
        icon = new()
        {
            Size = Marshal.SizeOf<Native.NotifyIcon>(), Window = window.Handle, Id = 1, Message = Clicked, Version = 4,
            Flags = 1 | 2 | 4 | 0x80, Tip = "PiPup-desktop", Info = "", InfoTitle = "",
        };
        var restarted = Native.RegisterWindowMessageW("TaskbarCreated");
        window.Received += (message, w, l) =>
        {
            if (message == restarted) Add();
            else if (message == Clicked && (uint)(l & 0xFFFF) is WM_CONTEXTMENU or NIN_SELECT or NIN_KEYSELECT)
                Open((short)(w & 0xFFFF), (short)(w >> 16 & 0xFFFF));
        };
    }

    /// <summary>The name of the picture, and what to say under the pointer.</summary>
    public void Show(string picture, string tip)
    {
        const uint file = 0x10, image = 1;
        var size = Native.GetSystemMetricsForDpi(49, Native.GetDpiForSystem());
        icon.Icon = Native.LoadImageW(0, Path.Combine(AppContext.BaseDirectory, "Assets", picture + ".ico"), image, size, size, file);
        icon.Tip = tip;
        if (!Native.Shell_NotifyIconW(1, ref icon)) Add();
    }

    private void Add()
    {
        Native.Shell_NotifyIconW(0, ref icon);
        Native.Shell_NotifyIconW(4, ref icon);
    }

    public void Remove() => Native.Shell_NotifyIconW(2, ref icon);

    private void Open(int x, int y)
    {
        if (isOpen) return;
        isOpen = true;
        var actions = new List<Action>();
        var handle = Build(menu(), actions);
        // without this the menu stays when someone clicks elsewhere
        Native.SetForegroundWindow(window.Handle);
        const uint returnChoice = 0x100, rightButton = 2;
        var choice = Native.TrackPopupMenuEx(handle, returnChoice | rightButton, x, y, window.Handle, 0);
        Native.PostMessageW(window.Handle, WM_NULL, 0, 0);
        Native.DestroyMenu(handle);
        isOpen = false;
        if (choice > 0) actions[choice - 1]();
    }

    private static nint Build(IEnumerable<MenuItem> items, List<Action> actions)
    {
        const uint grayed = 1, submenu = 0x10, separator = 0x800;
        var handle = Native.CreatePopupMenu();
        foreach (var item in items)
        {
            // an ampersand would underline the letter after it
            var text = item.Text?.Replace("&", "&&");
            if (text is null) Native.AppendMenuW(handle, separator, 0, null);
            else if (item.Items is { } inner) Native.AppendMenuW(handle, submenu | (item.IsEnabled ? 0 : grayed), Build(inner, actions), text);
            else
            {
                if (item.Action is { } action) actions.Add(action);
                Native.AppendMenuW(handle, item.IsEnabled && item.Action is not null ? 0 : grayed, item.Action is null ? 0 : actions.Count, text);
            }
        }
        return handle;
    }
}

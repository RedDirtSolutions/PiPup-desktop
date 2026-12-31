using System.Runtime.InteropServices;
using Windows.Devices.Display;

namespace PiPupDesktop;

/// <summary>
/// One display. Popups are laid out in boxes whose origin is the bottom left of the work area, in Windows'
/// scaled units; this is the only place that turns them into pixels.
/// </summary>
/// <param name="Id">Survives restarts and reconnecting the display.</param>
/// <param name="Scale">Pixels per unit, e.g. 1.25.</param>
internal sealed record Screen(string Id, bool IsPrimary, double Scale, Native.Rect Bounds, Native.Rect Work)
{
    public Box Area => new(0, 0, Work.Width / Scale, Work.Height / Scale);
    /// <summary>The whole display, taskbar included.</summary>
    public Box Full => FromPixels(Bounds);

    /// <summary>The top edge is exact, so that a popup which changes its height stays where it is.</summary>
    public Native.Rect ToPixels(Box b)
    {
        int left = Work.Left + Pixels(b.X), top = Work.Bottom - Pixels(b.MaxY);
        return new() { Left = left, Top = top, Right = left + Pixels(b.Width), Bottom = top + Pixels(b.Height) };
    }

    public Box FromPixels(Native.Rect r) =>
        new((r.Left - Work.Left) / Scale, (Work.Bottom - r.Bottom) / Scale, r.Width / Scale, r.Height / Scale);

    private int Pixels(double units) => (int)Math.Round(units * Scale, MidpointRounding.AwayFromZero);

    public long Overlap(Native.Rect r) =>
        Math.Max(0L, Math.Min(Bounds.Right, r.Right) - Math.Max(Bounds.Left, r.Left)) * Math.Max(0L, Math.Min(Bounds.Bottom, r.Bottom) - Math.Max(Bounds.Top, r.Top));

    public bool Contains(Native.Point p) => p.X >= Bounds.Left && p.X < Bounds.Right && p.Y >= Bounds.Top && p.Y < Bounds.Bottom;

    /// <summary>The connected displays, primary first.</summary>
    public static List<Screen> All()
    {
        var found = new List<Screen>();
        Native.EnumDisplayMonitors(0, 0, (monitor, _, _, _) =>
        {
            var info = new Native.MonitorInfo { Size = Marshal.SizeOf<Native.MonitorInfo>() };
            if (!Native.GetMonitorInfoW(monitor, ref info)) return true;
            var device = new Native.DisplayDevice { Size = Marshal.SizeOf<Native.DisplayDevice>() };
            const uint interfaceName = 1;
            var id = Native.EnumDisplayDevicesW(info.Device, 0, ref device, interfaceName) && device.Id != "" ? device.Id : info.Device;
            Native.GetDpiForMonitor(monitor, 0, out var dpi, out _);
            found.Add(new(id, (info.Flags & 1) != 0, Math.Max(96, dpi) / 96.0, info.Monitor, info.Work));
            return true;
        }, 0);
        return [.. found.OrderByDescending(s => s.IsPrimary)];
    }

    public async Task<string> Name()
    {
        try
        {
            var monitor = await DisplayMonitor.FromInterfaceIdAsync(Id);
            if (!string.IsNullOrWhiteSpace(monitor?.DisplayName)) return monitor.DisplayName;
        }
        catch (Exception) { }  // a remote or virtual display has no such name
        return IsPrimary ? "Main display" : "Display";
    }
}

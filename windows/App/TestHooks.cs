#if DEBUG
using System.Globalization;
using System.Runtime.InteropServices;
using System.Text.Json.Nodes;

namespace PiPupDesktop;

/// <summary>
/// Extra requests for the window tests: where popups are, and touches and drags on them. Only in Debug builds
/// started with PIPUP_TEST_SUITE. Distances are in Windows' scaled units and y grows upwards, as in the Mac app.
/// </summary>
internal static class TestHooks
{
    public static async Task<Reply?> Handle(Request request, PopupWindows windows, Preferences preferences)
    {
        if (TestOverrides.Suite is null || !request.Path.StartsWith("/test/")) return null;
        var q = request.Query;
        double Number(string key) => double.TryParse(q.GetValueOrDefault(key), CultureInfo.InvariantCulture, out var n) ? n : 0;
        bool? On(string key) => q.TryGetValue(key, out var v) ? v == "true" : null;
        var panel = windows.Panels.FirstOrDefault(p => p.Key == q.GetValueOrDefault("key"));
        switch (request.Path)
        {
            case "/test/windows":
                var area = Screen.All()[0].Area;
                return Reply.Json(new()
                {
                    ["area"] = Describe(area), ["scale"] = PopupLayout.Scale(area.Size) * preferences.SizeFactor,
                    ["windows"] = new JsonArray([.. windows.Panels.Select(Describe)]), ["escape"] = windows.Escape.IsClaimed,
                });
            case "/test/drag" or "/test/click":
                if (panel is null) return Reply.Text(404, "no window");
                var scale = Screen.All()[0].Scale;
                var frame = panel.Frame;
                var start = new Native.Point { X = frame.Left + (int)(Number("x") * scale), Y = frame.Top + (int)(Number("y") * scale) };
                var problem = await Touch.Drag(panel.Handle, start, (int)(Number("dx") * scale), (int)(-Number("dy") * scale));
                if (problem is not null) return Reply.Text(500, problem);
                break;
            case "/test/frames":
                var frames = new JsonObject();
                foreach (var p in windows.Panels)
                    if (p.View.Media?.Engine is CameraPage page)
                        frames[p.Key] = JsonNode.Parse(await page.Ask("cameras.map(c => [c.video.getVideoPlaybackQuality().totalVideoFrames, c.video.getVideoPlaybackQuality().droppedVideoFrames]).flat()"));
                return Reply.Json(frames);
            case "/test/escape": windows.Escape.SimulatePress(); break;
            case "/test/set":
                preferences.EscapeDismisses = On("escape") ?? preferences.EscapeDismisses;
                if (On("control") is { } allowed) preferences.AllowVolume = preferences.AllowDisplay = preferences.AllowApps = preferences.AllowPlayback = allowed;
                preferences.MuteAll = On("mute") ?? preferences.MuteAll;
                break;
            case "/test/sounds":
                return Reply.Json(new() { ["log"] = new JsonArray([.. windows.Sounds.Log.Select(l => JsonValue.Create(l))]), ["speaking"] = windows.Sounds.Speaking });
            case "/test/hover": if (panel is not null) panel.View.IsHovered = On("inside") == true; break;
            case "/test/reset": windows.ResetPlacements(); break;
            case "/test/size": preferences.SizeFactor = Number("factor"); break;
            case "/test/look": preferences.Look = q.GetValueOrDefault("look") == "classic" ? Look.Classic : Look.Native; break;
            case "/test/quit": _ = Quit(); break;
            default: return Reply.Text(404, "unknown test request");
        }
        return Reply.Text(200, "ok");
    }

    private static async Task Quit()
    {
        await Task.Delay(100);  // for the answer to leave
        ((App)Microsoft.UI.Xaml.Application.Current).Quit();
    }

    private static JsonNode Describe(PopupPanel panel)
    {
        var screens = Screen.All();
        var screen = screens.Find(s => s.Id == panel.ScreenId) ?? screens[0];
        var shown = new JsonObject
        {
            ["key"] = panel.Key, ["frame"] = Describe(Whole(screen.FromPixels(panel.Frame))), ["alpha"] = panel.Alpha, ["topmost"] = panel.IsTopmost,
            ["visible"] = panel.IsShown, ["moved"] = panel.Placement is not null, ["clickThrough"] = panel.IsClickThrough, ["allSpaces"] = panel.IsOnEveryDesktop,
            ["clock"] = panel.View.Clock.Text, ["countdown"] = panel.Countdown is not null, ["handle"] = panel.Handle,
        };
        if (panel.View.Media is { } media)
            shown["media"] = new JsonObject
            {
                ["playing"] = media.IsPlaying, ["problem"] = media.Problem ?? "", ["muted"] = media.IsMuted, ["width"] = media.PictureSize?.Width ?? 0,
                ["height"] = media.PictureSize?.Height ?? 0, ["picture"] = media.Picture is not null, ["poster"] = media.Poster is not null,
            };
        return shown;
    }

    /// <summary>Pixels do not always fall on whole units; popups are laid out in those, measured from the top.</summary>
    private static Box Whole(Box b)
    {
        double height = Math.Round(b.Height), top = Math.Round(b.MaxY);
        return new(Math.Round(b.X), top - height, Math.Round(b.Width), height);
    }

    private static JsonArray Describe(Box b) => [Math.Round(b.X, 3), Math.Round(b.Y, 3), Math.Round(b.Width, 3), Math.Round(b.Height, 3)];

    /// <summary>A finger on the screen, which leaves the real pointer where it is.</summary>
    private static class Touch
    {
        [StructLayout(LayoutKind.Sequential)]
        private struct TouchInfo { public Native.PointerInfo Pointer; public uint Flags, Mask; public Native.Rect Contact, Raw; public uint Orientation, Pressure; }

        [DllImport("user32")] private static extern bool InitializeTouchInjection(uint count, uint mode);
        [DllImport("user32")] private static extern bool InjectTouchInput(uint count, in TouchInfo contact);
        [DllImport("user32")] private static extern nint WindowFromPoint(Native.Point point);
        [DllImport("user32")] private static extern nint GetAncestor(nint window, uint what);

        private static bool isReady;

        /// <summary>Returns what went wrong, or null.</summary>
        public static async Task<string?> Drag(nint window, Native.Point start, int dx, int dy)
        {
            const uint inRange = 2, inContact = 4, down = 0x10000, update = 0x20000, up = 0x40000, root = 2;
            isReady = isReady || InitializeTouchInjection(1, 3);
            // never touch anything but the popup itself
            if (GetAncestor(WindowFromPoint(start), root) != window) return "the popup is not at that point";
            if (!Send(start, down | inRange | inContact)) return "no touch: " + Marshal.GetLastPInvokeError();
            await Task.Delay(40);
            var screens = Screen.All();
            int left = screens.Min(s => s.Bounds.Left), right = screens.Max(s => s.Bounds.Right) - 1, top = screens.Min(s => s.Bounds.Top), bottom = screens.Max(s => s.Bounds.Bottom) - 1;
            var at = start;
            for (var step = 1; step <= 10 && (dx, dy) != (0, 0); step++)
            {
                at = new() { X = Math.Clamp(start.X + dx * step / 10, left, right), Y = Math.Clamp(start.Y + dy * step / 10, top, bottom) };
                Send(at, update | inRange | inContact);
                await Task.Delay(16);
            }
            Send(at, up);
            await Task.Delay(60);
            return null;
        }

        private static bool Send(Native.Point at, uint flags) => InjectTouchInput(1, new TouchInfo
        {
            Pointer = new() { Type = 2, Flags = flags, Pixel = at }, Mask = 1,
            Contact = new() { Left = at.X - 2, Right = at.X + 2, Top = at.Y - 2, Bottom = at.Y + 2 },
        });
    }
}
#endif

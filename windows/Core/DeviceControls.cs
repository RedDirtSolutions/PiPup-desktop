using System.Globalization;
using System.Text.Json.Nodes;

namespace PiPupDesktop;

/// <summary>
/// What Home Assistant may do to the PC besides showing popups. Every part is off until the person at the PC
/// allows it; the app implements this, tests use a stand-in.
/// </summary>
public interface IDeviceControls
{
    bool AllowsVolume { get; }
    bool AllowsDisplay { get; }
    bool AllowsApps { get; }
    bool AllowsPlayback { get; }

    /// <summary>Null when there is no sound output.</summary>
    SystemVolume? Volume { get; }
    /// <summary><paramref name="level"/> is 0 to 1. False when the output has no volume of its own.</summary>
    bool SetVolume(double level);
    bool SetMuted(bool muted);

    bool IsDisplayOn { get; }
    /// <summary>Returns whether the display got there.</summary>
    Task<bool> SetDisplay(bool on);

    Task<IReadOnlyList<InstalledApp>> InstalledApps();
    /// <summary>Returns what went wrong, or null.</summary>
    Task<string?> Open(string? app, Uri? link);
    Task<bool> Send(PlaybackCommand command);
}

public sealed record SystemVolume(double Level, bool IsMuted, bool IsAdjustable);

public sealed record InstalledApp(string Id, string Name);

public enum PlaybackCommand { PlayPause, Play, Pause, Stop, Next, Previous }

public sealed partial class Device
{
    private static readonly Dictionary<string, PlaybackCommand> Keys = new()
    {
        ["play_pause"] = PlaybackCommand.PlayPause, ["play"] = PlaybackCommand.Play, ["pause"] = PlaybackCommand.Pause,
        ["stop"] = PlaybackCommand.Stop, ["next"] = PlaybackCommand.Next, ["previous"] = PlaybackCommand.Previous,
    };

    /// <summary>
    /// The parts of <c>/state</c> that make the integration create its control entities. Only what is allowed is
    /// there, so Home Assistant shows no switch that cannot work.
    /// </summary>
    private void AddControls(JsonObject state)
    {
        if (Controls is not { } c) return;
        if (c.AllowsDisplay) state["power"] = new JsonObject { ["canWake"] = true, ["canSleep"] = true, ["sleepMethod"] = "display" };
        if (c.AllowsVolume && c.Volume is { } volume) state["volume"] = Describe(volume);
        if (!c.AllowsVolume && !c.AllowsApps && !c.AllowsPlayback) return;
        var keys = new JsonArray();
        if (c.AllowsPlayback) foreach (var key in Keys.Keys) keys.Add(key);
        if (c.AllowsDisplay) keys.Add("wakeup");
        state["control"] = new JsonObject { ["launch"] = c.AllowsApps, ["keys"] = keys };
    }

    private static JsonObject Describe(SystemVolume v)
    {
        var percent = Math.Round(v.Level * 100, MidpointRounding.AwayFromZero);
        return new()
        {
            ["level"] = percent, ["step"] = percent, ["max"] = 100, ["muted"] = v.IsMuted, ["fixed"] = !v.IsAdjustable, ["absolute"] = v.IsAdjustable,
        };
    }

    /// <summary>Null when the path is not a control request.</summary>
    private async Task<Reply?> Control(Request request)
    {
        var q = request.Query;
        switch (request.Method, request.Path)
        {
            case ("POST", "/power"):
                return Controls is { AllowsDisplay: true } display ? await Power(q.GetValueOrDefault("state")?.ToLowerInvariant(), display) : NotAllowed("Display");
            case ("GET" or "POST", "/volume"):
                if (Controls is not { AllowsVolume: true } sound) return NotAllowed("Volume");
                if (sound.Volume is not { } volume) return Answer(501, "this PC has no sound output");
                return request.Method == "GET" ? Reply.Json(Describe(volume)) : ChangeVolume(q, volume, sound);
            case ("GET" or "POST", "/apps"):
                if (Controls is not { AllowsApps: true } apps) return NotAllowed("Apps and links");
                var list = new JsonArray();
                foreach (var app in await apps.InstalledApps()) list.Add(new JsonObject { ["package"] = app.Id, ["label"] = app.Name, ["tv"] = false });
                return Reply.Json(new() { ["apps"] = list });
            case ("POST", "/launch"):
                return Controls is { AllowsApps: true } launcher ? await Launch(q, launcher) : NotAllowed("Apps and links");
            case ("POST", "/key"): return await PressKey(q.GetValueOrDefault("key", "").ToLowerInvariant());
            default: return null;
        }
    }

    private static Reply NotAllowed(string part) =>
        Answer(501, $"not allowed on this PC; turn on {part} under Control in PiPup-desktop's settings there");

    private static Reply Answer(int status, string message, JsonObject? extra = null)
    {
        var body = extra ?? [];
        body["ok"] = status == 200;
        body["message"] = message;
        return Reply.Json(body, status);
    }

    private static async Task<Reply> Power(string? wanted, IDeviceControls controls)
    {
        bool on;
        switch (wanted)
        {
            case "on" or "wake" or "true" or "1": on = true; break;
            case "off" or "sleep" or "false" or "0": on = false; break;
            case "toggle": on = !controls.IsDisplayOn; break;
            default: return Reply.Invalid("state must be on, off or toggle");
        }
        var reached = await controls.SetDisplay(on);
        return Reply.Json(new()
        {
            ["state"] = on ? "on" : "off", ["ok"] = true, ["method"] = "display", ["reached"] = reached, ["screenOn"] = controls.IsDisplayOn,
        });
    }

    private static Reply ChangeVolume(IReadOnlyDictionary<string, string> q, SystemVolume now, IDeviceControls controls)
    {
        string? level = Given("level"), step = Given("step"), mute = Given("mute");
        string? Given(string key) => q.TryGetValue(key, out var v) && v != "" ? v.ToLowerInvariant() : null;
        if (new[] { level, step, mute }.Count(v => v is not null) != 1)
            return Answer(400, "give exactly one of level=0-100, step=up|down, mute=on|off|toggle");
        bool done;
        if (level is not null)
        {
            if (!double.TryParse(level, NumberStyles.Float, CultureInfo.InvariantCulture, out var percent) || percent is not (>= 0 and <= 100))
                return Answer(400, "level must be 0-100");
            done = controls.SetVolume(percent / 100);
        }
        else if (step is not null)
        {
            double? direction = step switch { "up" or "+" or "raise" => 1, "down" or "-" or "lower" => -1, _ => null };
            if (direction is null) return Answer(400, "step must be up or down");
            // 2%, like the volume keys
            done = controls.SetVolume(Math.Clamp(now.Level + direction.Value / 50, 0, 1));
        }
        else
        {
            var muted = mute == "toggle" ? !now.IsMuted : Fields.Switch(mute);
            if (muted is null) return Answer(400, "mute must be on, off or toggle");
            done = controls.SetMuted(muted.Value);
        }
        var after = Describe(controls.Volume ?? now);
        return done ? Answer(200, "ok", after) : Answer(501, "the sound output of this PC has no volume control", after);
    }

    private static async Task<Reply> Launch(IReadOnlyDictionary<string, string> q, IDeviceControls controls)
    {
        string? app = q.GetValueOrDefault("package"), text = q.GetValueOrDefault("uri");
        if (app == "") app = null;
        if (text == "") text = null;
        if (app is null && text is null) return Answer(400, "give package=<app> and/or uri=<link>");
        Uri? link = null;
        if (text is not null)
        {
            // a bare path such as C:\x or \\server\x also parses, as a file
            if (!Uri.TryCreate(text, UriKind.Absolute, out link)) return Answer(400, "uri is not a link");
            // a file could be a program, and so can what these Windows schemes open
            if (link.IsFile || link.IsUnc || link.Scheme is "shell" or "search-ms" or "ms-msdt" or "javascript" or "vbscript" or "data")
                return Answer(400, "files cannot be opened from Home Assistant");
        }
        var woke = false;
        if (controls.AllowsDisplay && !controls.IsDisplayOn && q.GetValueOrDefault("wake")?.ToLowerInvariant() != "false") woke = await controls.SetDisplay(true);
        if (await controls.Open(app, link) is { } problem) return Answer(404, problem);
        return Answer(200, "launched", new()
        {
            ["package"] = app, ["uri"] = text, ["woke"] = woke, ["maybeBlocked"] = false, ["screenOn"] = controls.IsDisplayOn,
        });
    }

    private async Task<Reply> PressKey(string name)
    {
        if (name == "wakeup")
        {
            if (Controls is not { AllowsDisplay: true } display) return NotAllowed("Display");
            var wasOn = display.IsDisplayOn;
            var on = await display.SetDisplay(true);
            return Answer(200, wasOn ? "already awake" : on ? "woke" : "the screen stayed off", new() { ["woke"] = on && !wasOn });
        }
        if (!Keys.TryGetValue(name, out var command))
            return Answer(400, $"PiPup-desktop knows these keys: {string.Join(", ", Keys.Keys)}, wakeup");
        if (Controls is not { AllowsPlayback: true } player) return NotAllowed("Playback");
        return await player.Send(command) ? Answer(200, $"sent {name}") : Answer(500, $"Windows did not take {name}");
    }
}

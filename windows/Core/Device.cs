using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace PiPupDesktop;

/// <summary>What the app has to tell the device about the PC it runs on.</summary>
public sealed record HostInfo(string Model, string Manufacturer, string SystemVersion);

/// <summary>Settings that survive a restart.</summary>
public interface IDeviceSettings
{
    string DeviceId { get; }
    string DeviceName { get; }
    string? Webhook { get; set; }
    string? UpdateSource { get; set; }
    bool UpdateChecks { get; set; }
    /// <summary>Addresses that may talk to this PC once it is paired.</summary>
    IReadOnlyList<string> TrustedAddresses { get; set; }
    bool OnlyTrusted { get; }
}

/// <summary>The PiPup device: answers Home Assistant's requests and reports state changes. Not thread-safe.</summary>
public sealed partial class Device
{
    /// <summary>
    /// The PiPup app version whose API this implements. The integration compares the x.y.z core to decide which
    /// features it may use; from 1.5.1 it also expects the TV app's own update source.
    /// </summary>
    public const string CompatibleVersion = "1.5.0";

    private readonly IDeviceSettings settings;
    private readonly HostInfo host;
    private readonly Pusher pusher;
    private readonly Func<byte[], Task<(int Width, int Height)?>> measurePicture;
    private readonly long startedAt = Environment.TickCount64;
    private bool screenOn = true, dreaming;
    /// <summary>How the newest popup's stream is doing.</summary>
    private int? firstFrameMs;
    private string? mediaProblem;

    public PopupStore Store { get; }
    public IDeviceControls? Controls { get; set; }
    public string Version { get; }
    public string? IntegrationVersion { get; private set; }
    public DateTime? LastContact { get; private set; }
    /// <summary>Latest address that was refused, so the app can offer to allow it.</summary>
    public string? BlockedAddress { get; private set; }
    /// <summary>Raised when anything above, or the pairing, changes.</summary>
    public event Action? Changed;

    /// <param name="measurePicture">Size of an uploaded picture without unpacking it; null when it is not one.</param>
    public Device(IDeviceSettings settings, HostInfo host, string appVersion, Func<byte[], Task<(int, int)?>> measurePicture,
                  PopupStore? store = null, Pusher? pusher = null)
    {
        this.settings = settings;
        this.host = host;
        this.measurePicture = measurePicture;
        this.pusher = pusher ?? new();
        Store = store ?? new();
        Version = $"{CompatibleVersion}+win.{appVersion}";
        Store.Changed += PopupChanged;
    }

    public bool IsPaired => settings.Webhook is not null;

    public void SetScreen(bool on, bool dreaming)
    {
        var changed = on != screenOn;
        screenOn = on;
        this.dreaming = dreaming;
        if (changed) Push(on ? "screen_on" : "screen_off");
    }

    public void AnnounceStart() => Push("started");

    /// <summary>A button press: tell Home Assistant, then close the popup unless it stays open.</summary>
    public void Press(PopupButton button, string key)
    {
        if (Store.Entries.FirstOrDefault(e => e.Key == key)?.Props is not { } props) return;
        if (WebUrl(props.Callback) is { } url)
            _ = pusher.SendOnce(url, Encode(new JsonObject
            {
                ["popup"] = props.Id, ["button"] = button.Id, ["label"] = button.Label,
                ["device"] = settings.DeviceId, ["name"] = settings.DeviceName,
            }));
        if (!(button.KeepOpen ?? props.ButtonsKeepOpen)) Store.Remove(key, RemovalReason.Button);
    }

    public void NoteMedia(string key, int? firstFrameMs, string? problem)
    {
        // only the newest popup is described in lastPopup
        if (Store.Last is not { } last || PopupStore.Key(last.Props.Id) != key) return;
        this.firstFrameMs = firstFrameMs ?? this.firstFrameMs;
        mediaProblem = problem;
    }

    public void Trust(string address)
    {
        if (!settings.TrustedAddresses.Contains(address)) settings.TrustedAddresses = [.. settings.TrustedAddresses, address];
        BlockedAddress = null;
        Changed?.Invoke();
    }

    public void ForgetPairing()
    {
        settings.Webhook = null;
        settings.TrustedAddresses = [];
        IntegrationVersion = null;
        LastContact = null;
        BlockedAddress = null;
        Changed?.Invoke();
    }

    // Requests

    public async Task<Reply> Handle(Request request)
    {
        // browsers put Origin on anything a page may change; controllers never send it
        if (request.Headers.ContainsKey("origin")) return Reply.Text(403, "requests from a web page are not accepted");
        if (!IsAllowed(request.RemoteAddress))
        {
            if (BlockedAddress != request.RemoteAddress)
            {
                BlockedAddress = request.RemoteAddress;
                Changed?.Invoke();
            }
            return Reply.Text(403, "this PC only accepts requests from its paired Home Assistant");
        }
        if (request.Headers.TryGetValue("x-ha-pipup-version", out var version))
        {
            var first = IntegrationVersion != version;
            IntegrationVersion = version[..Math.Min(40, version.Length)];
            LastContact = DateTime.UtcNow;
            if (first) Changed?.Invoke();
        }

        if (await Control(request) is { } reply) return reply;
        return (request.Method, request.Path) switch
        {
            ("GET" or "POST", "/state") => Reply.Json(State()),
            ("GET", "/settings") => SettingsReply(),
            ("POST", "/settings") => ChangeSettings(request),
            ("POST", "/notify") => await Notify(request),
            ("POST", "/cancel") => Cancel(request),
            ("POST", "/update") => Reply.Text(501, "the Windows app is not updated through Home Assistant"),
            ("POST", "/permissions/fix") => Reply.Json(new() { ["ok"] = false, ["reason"] = "Windows needs no such permissions" }, 501),
            (_, "/click" or "/media" or "/media/art" or "/media/seek" or "/screen.jpg") =>
                Reply.Json(new() { ["ok"] = false, ["message"] = "not supported by PiPup-desktop on this PC" }, 501),
            _ => Reply.Invalid($"unknown uri: {request.Path}"),
        };
    }

    private bool IsAllowed(string address) =>
        !settings.OnlyTrusted || !IsPaired || settings.TrustedAddresses.Count == 0
        || address is "127.0.0.1" or "::1" || settings.TrustedAddresses.Contains(address);

    private async Task<Reply> Notify(Request request)
    {
        try
        {
            var type = request.Headers.GetValueOrDefault("content-type", "application/json");
            PopupProps popup;
            if (type.StartsWith("application/json", StringComparison.OrdinalIgnoreCase)) popup = PopupProps.Parse(request.Body);
            else if (type.StartsWith("multipart/form-data", StringComparison.OrdinalIgnoreCase))
            {
                var form = MultipartForm.Parse(request.Body, type);
                var image = form.Files.GetValueOrDefault("image");
                if (image is not null) await CheckPicture(image);
                popup = PopupProps.Parse(form.Fields, image);
            }
            else throw new ProtocolException("invalid content-type");
            firstFrameMs = null;
            mediaProblem = null;
            Store.Notify(popup);
            return Reply.Text(200, Store.IsPaused ? "accepted; popups are paused on this PC" : "ok");
        }
        catch (ProtocolException e) { return Reply.Invalid(e.Message); }
    }

    /// <summary>
    /// Home Assistant should hear about a broken snapshot, and a few bytes can claim to be a picture that fills
    /// all memory.
    /// </summary>
    private async Task CheckPicture(byte[] data)
    {
        if (await measurePicture(data) is not { Width: > 0, Height: > 0 } size) throw new ProtocolException("could not decode the uploaded image");
        if ((long)size.Width * size.Height > 64_000_000 || size.Width > 65_535 || size.Height > 65_535)
            throw new ProtocolException($"image too large ({size.Width}x{size.Height})");
    }

    private Reply Cancel(Request request)
    {
        if (Fields.Switch(request.Query.GetValueOrDefault("all")) == true)
        {
            Store.RemoveAll(RemovalReason.Cancelled);
            return Reply.Text(200, "");
        }
        return Reply.Text(200, Store.Remove(request.Query.GetValueOrDefault("id"), RemovalReason.Cancelled) ? "" : "no such popup");
    }

    private Reply ChangeSettings(Request request)
    {
        var q = request.Query;
        bool? checks = null;
        if (q.TryGetValue("updateChecks", out var raw) && (checks = Fields.Switch(raw)) is null)
            return Reply.Invalid("updateChecks must be true or false");
        if (q.TryGetValue("webhook", out var webhook) && webhook != "" && WebUrl(webhook) is null)
            return Reply.Invalid("webhook must be an http(s) URL or empty");
        if (q.TryGetValue("updateSource", out var source) && source != "" && !source.StartsWith("github:") && WebUrl(source) is null)
            return Reply.Invalid("updateSource must be github:<owner>/<repo> or an http(s) URL");

        if (checks is { } on) settings.UpdateChecks = on;
        if (source is not null) settings.UpdateSource = source == "" ? null : source;
        if (webhook is not null)
        {
            settings.Webhook = webhook == "" ? null : webhook;
            if (webhook == "") settings.TrustedAddresses = [];
            else if (!settings.TrustedAddresses.Contains(request.RemoteAddress))
                settings.TrustedAddresses = [.. settings.TrustedAddresses, request.RemoteAddress];
            Changed?.Invoke();
            Push("settings");
        }
        return SettingsReply();
    }

    private Reply SettingsReply() => Reply.Json(new()
    {
        ["updateChecks"] = settings.UpdateChecks, ["updateSource"] = settings.UpdateSource,
        // the address is Home Assistant's secret, so only say whether there is one
        ["webhook"] = IsPaired,
    });

    private static Uri? WebUrl(string? text) =>
        Uri.TryCreate(text, UriKind.Absolute, out var url) && url.Scheme is "http" or "https" && url.Host != "" ? url : null;

    // State

    /// <summary>
    /// The <c>/state</c> document. <c>permissions</c> is left out on purpose: its presence makes the integration
    /// create entities this PC cannot back.
    /// </summary>
    public JsonObject State()
    {
        var now = Environment.TickCount64;
        JsonObject Summary(PopupEntry e) => new()
        {
            ["id"] = e.Props.Id, ["duration"] = e.Props.Duration, ["indefinite"] = e.Props.Indefinite, ["elapsed"] = (now - e.ShownAt) / 1000,
        };
        var popups = new JsonArray();
        foreach (var e in Store.Entries)
        {
            var popup = Summary(e);
            popup["position"] = e.Props.Position.ToString();
            popup["media"] = e.Props.Media?.TypeName;
            popups.Add(popup);
        }
        var push = pusher.Last;
        var state = new JsonObject
        {
            // the integration only accepts a device that says exactly this
            ["app"] = "PiPup",
            ["version"] = Version,
            ["id"] = settings.DeviceId,
            ["name"] = settings.DeviceName,
            ["visible"] = Store.Entries.Count > 0,
            ["screenOn"] = screenOn,
            ["dreaming"] = dreaming,
            ["popupsShown"] = Store.ShownCount,
            ["uptime"] = (now - startedAt) / 1000,
            ["device"] = new JsonObject { ["model"] = host.Model, ["manufacturer"] = host.Manufacturer, ["windows"] = host.SystemVersion },
            ["popups"] = popups,
            ["update"] = new JsonObject
            {
                ["checksEnabled"] = settings.UpdateChecks, ["source"] = settings.UpdateSource, ["available"] = false, ["installing"] = false,
            },
            ["haPipup"] = new JsonObject { ["connected"] = IntegrationVersion },
            ["push"] = new JsonObject
            {
                ["supported"] = true, ["webhook"] = IsPaired, ["lastEvent"] = push?.Event, ["lastStatus"] = push?.Status, ["lastError"] = push?.Error,
                ["lastSecondsAgo"] = push is null ? null : (int)(DateTime.UtcNow - push.At).TotalSeconds,
            },
        };
        if (Store.Entries.Count > 0) state["popup"] = Summary(Store.Entries[^1]);
        if (Store.Last is { } last)
            state["lastPopup"] = new JsonObject
            {
                ["id"] = last.Props.Id, ["position"] = last.Props.Position.ToString(), ["duration"] = last.Props.Duration,
                ["indefinite"] = last.Props.Indefinite, ["muted"] = last.Props.Media?.Muted,
                ["media"] = last.Props.Media is { } m ? new JsonObject { ["type"] = m.TypeName } : null,
                ["firstFrameMs"] = firstFrameMs, ["mediaError"] = mediaProblem,
                ["tts"] = !string.IsNullOrEmpty(last.Props.Tts), ["sound"] = !string.IsNullOrEmpty(last.Props.Sound),
                ["buttons"] = last.Props.Buttons.Count, ["secondsAgo"] = (int)(DateTime.UtcNow - last.At).TotalSeconds,
            };
        AddControls(state);
        return state;
    }

    private void PopupChanged(PopupEvent change)
    {
        switch (change)
        {
            case PopupEvent.Shown: Push("popup_shown", ("shownId", change.Id)); break;
            case PopupEvent.Replaced: Push("popup_replaced", ("shownId", change.Id), ("replacedId", change.Id)); break;
            case PopupEvent.Removed r:
                // the TV app's name for "closed by the person watching" is "back"
                Push("popup_removed", ("removedId", r.Id), ("reason", r.Reason == RemovalReason.Closed ? "back" : r.Reason.ToString().ToLowerInvariant()));
                break;
        }
        Changed?.Invoke();
    }

    private void Push(string name, params (string Key, string? Value)[] extra)
    {
        if (WebUrl(settings.Webhook) is not { } url) return;
        var body = State();
        body["event"] = name;
        foreach (var (key, value) in extra) body[key] = value;
        pusher.Push(url, name, Encode(body));
    }

    internal static byte[] Encode(JsonNode node) => Encoding.UTF8.GetBytes(node.ToJsonString(Compact));
    private static readonly JsonSerializerOptions Compact = new() { WriteIndented = false };
}

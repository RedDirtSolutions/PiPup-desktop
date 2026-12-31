using System.Numerics;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Hosting;
using Microsoft.Web.WebView2.Core;
using Color = global::Windows.UI.Color;

namespace PiPupDesktop;

/// <summary>A web view inside a popup. Its content never gets the keyboard, a camera or a microphone.</summary>
internal abstract class WebEngine : MediaEngine
{
    private static Task<CoreWebView2Environment>? shared;
    private static Task<CoreWebView2Environment> Shared => shared ??= CoreWebView2Environment.CreateWithOptionsAsync(
        null, Path.Combine(Preferences.Folder, "Web"), new CoreWebView2EnvironmentOptions
        {
            // popups are never the window in use, so a page must not be slowed down for that; and a camera is no
            // music player for the media keys
            AdditionalBrowserArguments = "--autoplay-policy=no-user-gesture-required --disable-background-timer-throttling "
                + "--disable-backgrounding-occluded-windows --disable-renderer-backgrounding "
                + "--disable-features=CalculateNativeWinOcclusion,HardwareMediaKeyHandling,MediaSessionService",
        }).AsTask();

    private readonly WebView2 web = new();
    private CornerRadius corners;
    private Task busy = Task.CompletedTask;
    private bool isReady;

    protected bool Stopped { get; private set; }
    protected CoreWebView2 Core => web.CoreWebView2;
    protected string Background { get; }
    public sealed override FrameworkElement View => web;

    protected WebEngine(bool transparent)
    {
        Background = transparent ? "transparent" : "#000";
        web.DefaultBackgroundColor = transparent ? Color.FromArgb(0, 0, 0, 0) : Color.FromArgb(255, 0, 0, 0);
        web.SizeChanged += (_, _) => Clip();
        web.Loaded += (_, _) => Clip();
    }

    /// <summary>A file from Pages, with the <c>__NAMES__</c> in it replaced.</summary>
    protected static string Page(string name, params (string Name, string Value)[] values)
    {
        using var reader = new StreamReader(typeof(WebEngine).Assembly.GetManifestResourceStream(name)!, Encoding.UTF8);
        return values.Aggregate(reader.ReadToEnd(), (text, v) => text.Replace($"__{v.Name}__", v.Value));
    }

    /// <summary>JSON that is also safe inside a script element.</summary>
    protected static string Json(JsonNode value) => value.ToJsonString().Replace("</", "<\\/");

    public sealed override void Start() => busy = Begin();

    private async Task Begin()
    {
        try { await web.EnsureCoreWebView2Async(await Shared); }
        catch (Exception e)
        {
            shared = null;
            if (!Stopped) Failed?.Invoke("the Microsoft Edge WebView2 Runtime did not start: " + e.Message);
            return;
        }
        if (Stopped) return;
        isReady = true;
        var settings = Core.Settings;
        settings.AreDefaultContextMenusEnabled = settings.AreDevToolsEnabled = settings.IsStatusBarEnabled = false;
        settings.AreBrowserAcceleratorKeysEnabled = settings.IsPasswordAutosaveEnabled = settings.IsGeneralAutofillEnabled = false;
        Core.PermissionRequested += (_, e) => e.State = CoreWebView2PermissionState.Deny;
        Core.DownloadStarting += (_, e) => e.Cancel = true;
        Core.LaunchingExternalUriScheme += (_, e) => e.Cancel = true;
        Core.ScriptDialogOpening += (_, _) => { };
        settings.AreDefaultScriptDialogsEnabled = false;
        Core.NewWindowRequested += async (_, e) =>
        {
            // links meant for a new window open in the browser
            e.Handled = true;
            if (e.IsUserInitiated && Web.Address(e.Uri) is { } link) await global::Windows.System.Launcher.LaunchUriAsync(link.Url);
        };
        Core.WebMessageReceived += (_, e) => { if (!Stopped) Heard(JsonNode.Parse(e.WebMessageAsJson)!); };
        Core.ProcessFailed += (_, e) =>
        {
            if (Stopped || e.ProcessFailedKind is not (CoreWebView2ProcessFailedKind.RenderProcessExited or CoreWebView2ProcessFailedKind.RenderProcessUnresponsive)) return;
            Crashed();
        };
        Clip();
        try { await Open(); }
        catch (Exception) when (Stopped) { }  // closed meanwhile
    }

    protected abstract Task Open();
    protected abstract void Heard(JsonNode message);
    protected abstract void Crashed();

    public sealed override void Stop()
    {
        if (Stopped) return;
        Stopped = true;
        // WebView2 crashes when it is closed while it starts
        if (isReady) web.Close();
        else busy = CloseLater(busy);
    }

    private async Task CloseLater(Task started)
    {
        await started;
        web.Close();
    }

    public sealed override Task Finished => busy;

    public override void Round(CornerRadius corners)
    {
        this.corners = corners;
        Clip();
    }

    private void Clip()
    {
        if (Stopped || web.XamlRoot is null || ElementCompositionPreview.GetElementChildVisual(web) is not { } visual) return;
        // the page is drawn in pixels, whatever the scale of the screen
        var scale = (float)web.XamlRoot.RasterizationScale;
        Vector2 Corner(double radius) => new((float)radius * scale);
        visual.Clip = visual.Compositor.CreateRectangleClip(0, 0, (float)web.ActualWidth * scale, (float)web.ActualHeight * scale,
            Corner(corners.TopLeft), Corner(corners.TopRight), Corner(corners.BottomRight), Corner(corners.BottomLeft));
    }

    protected void Run(string script) { if (!Stopped && Core is not null) _ = Core.ExecuteScriptAsync(script); }

#if DEBUG
    public async Task<string> Ask(string script) => await Core.ExecuteScriptAsync(script);
#endif
}

/// <summary>
/// One or more WebRTC cameras (WHEP) in a web view, which brings its own WebRTC stack.
///
/// The page only draws. Its offers go through the app, so the cameras may live on any server and their addresses
/// and passwords never enter the page.
/// </summary>
internal sealed class CameraPage(IReadOnlyList<Tile> tiles, int columns, double gap, bool muted, bool transparent) : WebEngine(transparent)
{
    private bool muted = muted;

    protected override Task Open()
    {
        var list = new JsonArray();
        foreach (var t in tiles) list.Add(new JsonObject { ["label"] = t.Label ?? "", ["poster"] = t.Poster ?? "" });
        Core.NavigateToString(Page("cameras.html", ("TILES", Json(list)), ("MUTED", muted ? "true" : "false"), ("BACKGROUND", Background),
            ("COLUMNS", $"{columns}"), ("ROWS", $"{(tiles.Count + columns - 1) / columns}"), ("GAP", $"{(int)Math.Clamp(gap, 0, 64)}")));
        return Task.CompletedTask;
    }

    public override void SetMuted(bool muted)
    {
        this.muted = muted;
        Run($"setMuted({(muted ? "true" : "false")})");
    }

    protected override void Heard(JsonNode m)
    {
        if (m is not JsonObject || (int?)m["tile"] is not { } tile || tile < 0 || tile >= tiles.Count) return;
        switch ((string?)m["type"])
        {
            case "playing": Playing?.Invoke(new((double?)m["width"] ?? 0, (double?)m["height"] ?? 0)); break;
            case "error":
                var name = tiles.Count > 1 ? (tiles[tile].Label ?? $"camera {tile + 1}") + ": " : "";
                var message = (string?)m["message"] ?? "unknown error";
                Failed?.Invoke(name + message[..Math.Min(120, message.Length)]);
                break;
            case "offer": _ = Offer((int)m["id"]!, tiles[tile].Uri, (string)m["sdp"]!); break;
        }
    }

    /// <summary>Hands a tile's offer to its camera server and gives the page the answer.</summary>
    private async Task Offer(int id, string uri, string sdp)
    {
        var reply = new JsonObject { ["id"] = id };
        try
        {
            using var request = Web.Request(uri, HttpMethod.Post);
            if (request is null) reply["problem"] = "bad camera address";
            else
            {
                request.Content = new ByteArrayContent(Encoding.UTF8.GetBytes(sdp)) { Headers = { ContentType = new("application/sdp") } };
                using var answer = await Web.Client.SendAsync(request);
                if (answer.IsSuccessStatusCode) reply["answer"] = await answer.Content.ReadAsStringAsync();
                else reply["problem"] = $"HTTP {(int)answer.StatusCode}";
            }
        }
        catch (HttpRequestException e) { reply["problem"] = e.InnerException?.Message ?? e.Message; }
        catch (OperationCanceledException) { reply["problem"] = "no answer"; }
        if (!Stopped) Core.PostWebMessageAsJson(reply.ToJsonString());
    }

    protected override void Crashed()
    {
        Failed?.Invoke("the video process stopped");
        _ = Open();
    }
}

/// <summary>Any web page, including the MJPEG address the integration sends for a camera entity.</summary>
internal sealed class WebPage(WebMedia media, bool muted) : WebEngine(media.Transparent)
{
    private readonly (Uri Url, string? User, string? Password)? address = Web.Address(media.Uri);
    private bool showsMjpeg, hasVideo, triedLogin;
    private int crashes;
    private CancellationTokenSource? settling;

    protected override async Task Open()
    {
        if (address is not { } a)
        {
            Failed?.Invoke("not a web address");
            return;
        }
        await Core.AddScriptToExecuteOnDocumentCreatedAsync(Page("page.js", ("MUTED", muted ? "true" : "false")));
        if (Stopped) return;
        Core.BasicAuthenticationRequested += (_, e) =>
        {
            // offered once, and to nobody else: cameras lock an address out after a few failed logins
            if (a.User is not null && !triedLogin && Uri.TryCreate(e.Uri, UriKind.Absolute, out var asked) && asked.Authority == a.Url.Authority)
            {
                triedLogin = true;
                e.Response.UserName = a.User;
                e.Response.Password = a.Password;
            }
            else e.Cancel = true;
        };
        Core.NavigationStarting += (_, e) =>
        {
            if (!e.Uri.StartsWith("http", StringComparison.OrdinalIgnoreCase) && !e.Uri.StartsWith("about:") && !e.Uri.StartsWith("data:")
                && !e.Uri.StartsWith("blob:")) e.Cancel = true;
        };
        Core.WebResourceResponseReceived += (_, e) => Look(e, a.Url);
        Core.ContentLoading += (_, e) => { if (!showsMjpeg && !e.IsErrorPage) Settle(); };
        Core.NavigationCompleted += (_, e) =>
        {
            if (Stopped || showsMjpeg) return;
            if (e.HttpStatusCode >= 400) Failed?.Invoke($"HTTP {e.HttpStatusCode}");
            else if (!e.IsSuccess && e.WebErrorStatus != CoreWebView2WebErrorStatus.OperationCanceled) Failed?.Invoke(Words(e.WebErrorStatus));
        };
        Core.Navigate(a.Url.AbsoluteUri);
    }

    /// <summary>Edge shows a bare MJPEG stream at its own size; an image element makes it fit.</summary>
    private void Look(CoreWebView2WebResourceResponseReceivedEventArgs e, Uri url)
    {
        if (Stopped || showsMjpeg || e.Response is not { } response || !Uri.TryCreate(e.Request.Uri, UriKind.Absolute, out var from) || from != url) return;
        if (!response.Headers.Contains("Content-Type")
            || !response.Headers.GetHeader("Content-Type").StartsWith("multipart/x-mixed-replace", StringComparison.OrdinalIgnoreCase)) return;
        showsMjpeg = true;
        settling?.Cancel();
        Core.NavigateToString(Page("mjpeg.html", ("BACKGROUND", Background), ("URL", Json(JsonValue.Create(url.AbsoluteUri)))));
    }

    /// <summary>The page has painted. Unless it holds a video, that is its first picture.</summary>
    private async void Settle()
    {
        settling?.Cancel();
        var stop = (settling = new()).Token;
        try
        {
            await Task.Delay(700, stop);
            if (!hasVideo) Playing?.Invoke(null);
            // a page whose video never starts still beats a poster that never leaves
            await Task.Delay(20_000, stop);
            Playing?.Invoke(null);
        }
        catch (OperationCanceledException) { }
    }

    protected override void Heard(JsonNode message)
    {
        if (message.GetValueKind() != JsonValueKind.String) return;
        switch ((string)message!)
        {
            case "playing": Playing?.Invoke(null); break;
            case "video": hasVideo = true; break;
            case "sound": SoundFound?.Invoke(); break;
            case "failed": Failed?.Invoke("the camera picture stopped"); break;
        }
    }

    protected override void Crashed()
    {
        Failed?.Invoke("the page crashed");
        if (++crashes <= 2) Core.Reload();
    }

    public override void SetMuted(bool muted) => Run($"window.__pipupMute?.({(muted ? "true" : "false")})");

    private static string Words(CoreWebView2WebErrorStatus status) => status switch
    {
        CoreWebView2WebErrorStatus.HostNameNotResolved => "the address does not exist",
        CoreWebView2WebErrorStatus.Timeout => "no answer",
        CoreWebView2WebErrorStatus.CannotConnect or CoreWebView2WebErrorStatus.ServerUnreachable => "the server cannot be reached",
        CoreWebView2WebErrorStatus.CertificateCommonNameIsIncorrect or CoreWebView2WebErrorStatus.CertificateExpired
            or CoreWebView2WebErrorStatus.CertificateIsInvalid or CoreWebView2WebErrorStatus.CertificateRevoked => "the server's certificate is not valid",
        _ => $"the page did not load ({status})",
    };
}

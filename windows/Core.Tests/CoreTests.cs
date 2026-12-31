using System.Net;
using System.Net.Http.Json;
using System.Text;
using System.Text.Json.Nodes;
using PiPupDesktop;
using Xunit;
using Item = PiPupDesktop.PopupLayout.Item;

namespace Core.Tests;

public class PopupPropsTests
{
    private static PopupProps Props(string json) => PopupProps.Parse(Encoding.UTF8.GetBytes(json));

    [Fact]
    public void DefaultsMatchTheTvApp()
    {
        var p = Props("{}");
        Assert.Equal((30, Position.TopRight, 16.0, 12.0), (p.Duration, p.Position, p.TitleSize, p.MessageSize));
        Assert.True(p.DismissScreensaver && p.Touch && p.Media is null && p.Buttons.Count == 0);
    }

    [Theory]
    [InlineData(0, "TopRight"), InlineData(1, "TopLeft"), InlineData(2, "BottomRight"), InlineData(3, "BottomLeft"), InlineData(4, "Center")]
    [InlineData(5, "TopCenter"), InlineData(6, "BottomCenter"), InlineData(7, "CenterLeft"), InlineData(8, "CenterRight")]
    public void PositionsKeepTheirProtocolOrder(int index, string name)
    {
        Assert.Equal(name, Props($$"""{"position": {{index}}}""").Position.ToString());
        Assert.Equal(index, (int)Props($$"""{"position": "{{name}}"}""").Position);
    }

    [Fact]
    public void ParsesTheStreetCameraPopup()
    {
        var p = Props("""
            {"duration":600,"position":0,"id":"security_camera","title":"Street, front","padding":6,"titleSize":12,
             "stack":"vertical","somethingNew":{"a":1},
             "media":{"whep":{"uri":"http://go2rtc:1984/api/webrtc?src=ch2_sub","width":360,"height":295,"muted":true,
                              "poster":"http://frigate/latest.jpg"}}}
            """);
        var s = Assert.IsType<WhepMedia>(p.Media);
        Assert.True(s is { Width: 360, Height: 295, StartsMuted: true, Poster: not null });
        Assert.Equal((StackAxis.Vertical, 6.0), (p.StackAxis, p.Padding));
    }

    [Fact]
    public void GridDropsEmptyTilesAndStopsAtNine()
    {
        var items = string.Join(",", Enumerable.Range(1, 12).Select(i => $$"""{"uri":"http://x/{{i}}"}""").Prepend("""{"uri":""}"""));
        var g = Assert.IsType<GridMedia>(Props("""{"media":{"grid":{"items":[ITEMS],"fullscreen":true}}}""".Replace("ITEMS", items)).Media);
        Assert.True(g.Tiles.Count == 9 && g.Tiles[0].Uri == "http://x/1" && g.Fullscreen && g.Columns == 3);
    }

    [Theory]
    [InlineData("[]"), InlineData("nonsense"), InlineData(""), InlineData("""{"position":9}"""), InlineData("""{"duration":"soon"}""")]
    [InlineData("""{"titleSize":[1]}"""), InlineData("""{"media":{"hologram":{}}}"""), InlineData("""{"media":{"whep":{}}}""")]
    [InlineData("""{"buttons":[{"id":"x"}]}"""), InlineData("""{"duration":1e300}"""), InlineData("""{"duration":1e999}""")]
    [InlineData("""{"title":{"a":1}}"""), InlineData("""{"clock":3}"""), InlineData("""{"buttons":[1]}"""), InlineData("""{"touch":"maybe"}""")]
    public void RejectsBadInput(string json) => Assert.Throws<ProtocolException>(() => Props(json));

    [Fact]
    public void ResendsWithANewTokenOrClockCountAsTheSamePopup()
    {
        const string media = """ "media":{"grid":{"items":[{"uri":"a"}]}},"buttons":[{"id":"1","label":"x"}] """;
        var a = Props("""{"id":"a","title":"t","duration":5,"callback":"http://h/1","clock":{"seconds":1},MEDIA}""".Replace("MEDIA", media));
        var b = Props("""{"id":"a","title":"t","duration":9,"callback":"http://h/2","clock":{"seconds":4},MEDIA}""".Replace("MEDIA", media));
        Assert.True(a.SameContent(b));
        Assert.False(a.SameContent(Props("""{"id":"a","title":"other"}""")));
    }

    [Fact]
    public void SnapshotFormFromPythonText()
    {
        var p = PopupProps.Parse(new Dictionary<string, string>
        {
            ["duration"] = "15", ["position"] = "3", ["showProgress"] = "True", ["titleSize"] = "18.0", ["imageWidth"] = "640",
            ["clock"] = "{'seconds': 3}", ["opacity"] = "0.5",
        }, [1]);
        Assert.Equal((15, Position.BottomLeft, true, 18.0, 0.5), (p.Duration, p.Position, p.ShowProgress, p.TitleSize, p.Opacity!.Value));
        Assert.Equal(new UploadMedia([1], 640), p.Media);
    }

    [Fact]
    public void MultipartKeepsBinaryIntact()
    {
        byte[] image = [0xFF, 0xD8, 13, 10, 45, 45, 0, 13, 10];
        byte[] body = [.. Encoding.UTF8.GetBytes("--B\r\nContent-Disposition: form-data; name=\"title\"\r\n\r\nHé\r\n--B\r\nContent-Disposition: form-data; name=\"image\"; filename=\"s.jpg\"\r\n\r\n"),
                       .. image, .. "\r\n--B--\r\n"u8];
        var form = MultipartForm.Parse(body, "multipart/form-data; boundary=B");
        Assert.Equal("Hé", form.Fields["title"]);
        Assert.Equal(image, form.Files["image"]);
    }
}

public class ClockTests
{
    private static ClockReport Report(int s, bool running = true, int ahead = 6) => new(s, running, ahead);

    [Fact]
    public void CountsUntilTheLimit()
    {
        var c = new PopupClock(Report(58), 0);
        Assert.Equal(("0:58", "1:01"), (c.Text(0), c.Text(3000)));
        Assert.Equal(4000, c.NextTick(3200));
        Assert.Equal(64, c.Seconds(60_000));
        Assert.Null(c.NextTick(6000));
    }

    [Fact]
    public void PausedStandsStill()
    {
        var c = new PopupClock(Report(3725, false), 0);
        Assert.Equal("1:02:05", c.Text(30_000));
        Assert.Null(c.NextTick(0));
        Assert.Equal("0:00", new PopupClock(Report(-5, false), 0).Text(0));
    }

    [Fact]
    public void SmallDifferencesDoNotJump()
    {
        var c = new PopupClock(Report(10), 0);
        c.Update(Report(14), 5100);
        Assert.Equal((15, 20), (c.Seconds(5100), c.Seconds(60_000)));
        c.Update(Report(100), 8000);
        Assert.Equal(101, c.Seconds(9000));
        c.Update(Report(102, false), 10_000);
        Assert.Equal(102, c.Seconds(20_000));
    }
}

public class LayoutTests
{
    private static readonly Box Area = new(0, 0, 1920, 1080);

    private static List<Box> Stack(Position position, StackAxis axis, IEnumerable<Size2> sizes, Box? area = null, double scale = 1)
    {
        var items = sizes.Select((s, i) => new Item($"{i}", s, position, axis)).ToList();
        var frames = PopupLayout.Arrange(items, area ?? Area, scale);
        return items.Select(i => frames[i.Key]).ToList();
    }

    private static bool Contains(Box a, Box b) => b.X >= a.X && b.Y >= a.Y && b.MaxX <= a.MaxX && b.MaxY <= a.MaxY;

    [Theory]
    [InlineData(Position.TopRight, 1700, 960), InlineData(Position.TopLeft, 20, 960), InlineData(Position.BottomRight, 1700, 20)]
    [InlineData(Position.BottomLeft, 20, 20), InlineData(Position.Center, 860, 490), InlineData(Position.TopCenter, 860, 960)]
    [InlineData(Position.BottomCenter, 860, 20), InlineData(Position.CenterLeft, 20, 490), InlineData(Position.CenterRight, 1700, 490)]
    public void FixedPopupsSitAtTheirCornerWithTheTvMargin(Position position, double x, double y) =>
        Assert.Equal(new Box(x, y, 200, 100), PopupLayout.Arrange([new("a", new(200, 100), position, null)], Area, 1)["a"]);

    [Fact]
    public void StacksGrowAwayFromTheirCorner()
    {
        var down = Stack(Position.TopRight, StackAxis.Vertical, [new(300, 200), new(200, 100)]);
        Assert.Equal((1060, down[0].Y - 12, 1900, 1900), (down[0].MaxY, down[1].MaxY, down[0].MaxX, down[1].MaxX));
        var left = Stack(Position.BottomRight, StackAxis.Horizontal, [new(282, 250), new(282, 250)]);
        Assert.Equal((1900, left[0].X - 12, 20), (left[0].MaxX, left[1].MaxX, left[1].Y));
    }

    [Fact]
    public void CentredStackKeepsTheFirstPopupCentred()
    {
        Size2[] sizes = [new(200, 100), new(200, 60)];
        var down = Stack(Position.CenterLeft, StackAxis.Vertical, sizes);
        Assert.Equal((540, down[0].Y - 12), (down[0].MidY, down[1].MaxY));
        var right = Stack(Position.TopCenter, StackAxis.Horizontal, sizes);
        Assert.Equal((960, right[0].MaxX + 12), (right[0].MidX, right[1].X));
    }

    [Fact]
    public void SixCameraTilesFitOneRowOnASmallScreen()
    {
        var screen = new Box(0, 0, 1440, 870);
        var scale = PopupLayout.Scale(screen.Size);
        Assert.Equal(0.75, scale);
        var f = Stack(Position.BottomRight, StackAxis.Horizontal, Enumerable.Repeat(new Size2(282 * scale, 250 * scale), 6), screen, scale);
        Assert.All(f, b => Assert.True(b.Y == 15 && Contains(screen, b)));
    }

    [Fact]
    public void LongStacksWrapAndNeverOverlapOrLeaveTheScreen()
    {
        foreach (var position in Enum.GetValues<Position>().Where(p => p != Position.Center))
            foreach (var axis in Enum.GetValues<StackAxis>())
            {
                var f = Stack(position, axis, Enumerable.Repeat(new Size2(400, 250), 6));
                for (var i = 0; i < f.Count; i++)
                {
                    Assert.True(Contains(Area, f[i]), $"{position} {axis}");
                    for (var j = i + 1; j < f.Count; j++)
                        Assert.True(f[i].MaxX <= f[j].X || f[j].MaxX <= f[i].X || f[i].MaxY <= f[j].Y || f[j].MaxY <= f[i].Y, $"{position} {axis}");
                }
            }
    }

    [Fact]
    public void FixedPopupsDoNotPushStacks()
    {
        var f = PopupLayout.Arrange([new("fixed", new(100, 100), Position.TopRight, null), new("stacked", new(100, 100), Position.TopRight, StackAxis.Vertical)], Area, 1);
        Assert.Equal(f["fixed"], f["stacked"]);
    }

    [Fact]
    public void CentreAndFullScreenNeverStack()
    {
        var p = new PopupProps { Stack = "Vertical" };
        Assert.Equal(StackAxis.Vertical, p.StackAxis);
        Assert.Null((p with { Position = Position.Center }).StackAxis);
        Assert.Null((p with { Fullscreen = true }).StackAxis);
    }

    [Fact]
    public void DraggedPopupHoldsItsNearestCornerAndStaysInView()
    {
        var dropped = new Box(1500, 700, 300, 200);
        var p = Placement.Of(dropped, Area, "s");
        Assert.Equal(dropped, p.Frame(dropped.Size, Area));
        var grown = p.Frame(new(500, 400), Area);
        Assert.Equal((dropped.MaxX, dropped.MaxY), (grown.MaxX, grown.MaxY));
        var small = new Box(-800, 100, 800, 500);
        Assert.True(Contains(small, Placement.Of(new(900, 500, 300, 200), Area, "s").Frame(new(300, 200), small)));
    }
}

public class CameraTests
{
    [Fact]
    public void FindsKeyframes()
    {
        Assert.True(CameraVideo.IsKeyframe([0, 0, 0, 1, 0x67, 9, 0, 0, 1, 0x65, 1], false));
        Assert.False(CameraVideo.IsKeyframe([0, 0, 0, 1, 0x41, 9], false));
        Assert.True(CameraVideo.IsKeyframe([0, 0, 1, 19 << 1, 1], true));
        Assert.False(CameraVideo.IsKeyframe([0, 0, 1, 1 << 1, 1], true));
        Assert.False(CameraVideo.IsKeyframe([0, 0, 1], false) || CameraVideo.IsKeyframe([], true));
    }

    [Fact]
    public void KeyframesCarryTheirDescription()
    {
        byte[] setup = [0, 0, 0, 1, 0x67, 9, 0, 0, 1, 0x68, 8], bare = [0, 0, 0, 1, 0x65, 1], own = [0, 0, 1, 0x67, 7, 0, 0, 1, 0x65, 1];
        Assert.Equal([.. setup, .. bare], CameraVideo.WithSetup(bare, setup, false));
        Assert.Same(own, CameraVideo.WithSetup(own, setup, false));
        Assert.Same(bare, CameraVideo.WithSetup(bare, [1, 0x64, 0], false));
        Assert.Same(bare, CameraVideo.WithSetup(bare, [], true));
    }

    [Fact]
    public void WrapsAac()
    {
        // AAC-LC, 16 kHz, mono
        var wrap = CameraVideo.AacHeader([0x14, 0x08])!;
        Assert.Equal([0xFF, 0xF1, 0x60, 0x40, 0x01, 0x3F, 0xFC, 7, 8], wrap([7, 8]));
        Assert.Null(CameraVideo.AacHeader([0x14]));
    }

    [Fact]
    public void TelephoneSound()
    {
        Assert.Equal([0, 0, -32124, 32124], G711.Decode([0xFF, 0x7F, 0x00, 0x80], false));
        Assert.Equal([8, -8, -32256, 32256], G711.Decode([0xD5, 0x55, 0x2A, 0xAA], true));
    }
}

internal sealed class Recorder : IPopupPresenter
{
    public List<string> Calls { get; } = [];
    public void Show(PopupEntry p) => Calls.Add($"show {p.Key}");
    public void Redraw(PopupEntry p) => Calls.Add($"redraw {p.Key}");
    public void Refresh(PopupEntry p) => Calls.Add($"refresh {p.Key}");
    public void Remove(PopupEntry p, RemovalReason reason) => Calls.Add($"remove {p.Key} {reason}");
}

internal sealed class MemorySettings : IDeviceSettings
{
    public string DeviceId => "id-1";
    public string DeviceName => "Test PC";
    public string? Webhook { get; set; }
    public string? UpdateSource { get; set; }
    public bool UpdateChecks { get; set; } = true;
    public IReadOnlyList<string> TrustedAddresses { get; set; } = [];
    public bool OnlyTrusted => true;
}

internal sealed class Inbox(params int[] statuses)
{
    private readonly Queue<int> replies = new(statuses);
    public List<(string Url, JsonNode Body)> Posts { get; } = [];
    public Task<int> Take(Uri url, byte[] body)
    {
        lock (Posts)
        {
            Posts.Add((url.ToString(), JsonNode.Parse(body)!));
            return Task.FromResult(replies.TryDequeue(out var s) ? s : 200);
        }
    }
}

internal sealed class FakeControls : IDeviceControls
{
    public bool Allowed = true;
    public bool AllowsVolume => Allowed;
    public bool AllowsDisplay => Allowed;
    public bool AllowsApps => Allowed;
    public bool AllowsPlayback => Allowed;
    public SystemVolume? Volume { get; set; } = new(0.5, false, true);
    public bool IsDisplayOn { get; private set; } = true;
    public List<string> Done { get; } = [];
    public bool SetVolume(double level)
    {
        if (!Volume!.IsAdjustable) return false;
        Volume = Volume with { Level = level };
        return true;
    }
    public bool SetMuted(bool muted) { Volume = Volume! with { IsMuted = muted }; return true; }
    public Task<bool> SetDisplay(bool on) { IsDisplayOn = on; return Task.FromResult(true); }
    public Task<IReadOnlyList<InstalledApp>> InstalledApps() => Task.FromResult<IReadOnlyList<InstalledApp>>([new("com.x", "X")]);
    public Task<string?> Open(string? app, Uri? link) { Done.Add($"{app ?? "-"} {link?.ToString() ?? "-"}"); return Task.FromResult<string?>(null); }
    public Task<bool> Send(PlaybackCommand command) { Done.Add(command.ToString()); return Task.FromResult(true); }
}

public class DeviceTests
{
    private readonly MemorySettings settings = new();
    private readonly Recorder recorder = new();
    private readonly Inbox inbox = new();
    private readonly FakeControls controls = new();
    private readonly Device device;

    public DeviceTests()
    {
        device = new(settings, new("Model", "Maker", "11"), "0.1.0", d => Task.FromResult<(int, int)?>(d.Length == 0 ? null : (d[0] * 1000, 1000)),
                     pusher: new(inbox.Take, TimeSpan.FromMilliseconds(20))) { Controls = controls };
        device.Store.Presenter = recorder;
    }

    private async Task<Reply> Post(string path, string query = "", string? json = null, string from = "192.168.1.90", params (string, string)[] headers)
    {
        var h = headers.ToDictionary(p => p.Item1, p => p.Item2);
        if (json is not null) h.TryAdd("content-type", "application/json");
        var q = query.Split('&', StringSplitOptions.RemoveEmptyEntries).Select(p => p.Split('=', 2)).ToDictionary(p => p[0], p => p[1]);
        return await device.Handle(new("POST", path, q, h, Encoding.UTF8.GetBytes(json ?? ""), from));
    }

    private async Task<(int, JsonNode)> Ask(string path, string query = "")
    {
        var r = await Post(path, query);
        return (r.Status, JsonNode.Parse(r.Body)!);
    }

    private static async Task<bool> Eventually(Func<bool> condition)
    {
        for (var i = 0; i < 300; i++)
        {
            if (condition()) return true;
            await Task.Delay(10);
        }
        return false;
    }

    [Fact]
    public async Task UpdatesInPlaceRedrawsAndReplaces()
    {
        foreach (var json in new[] { """{"id":"a","title":"1"}""", """{"id":"b"}""", """{"id":"a","title":"1","duration":60}""", """{"id":"a","title":"2"}""",
                                     """{"id":"a","title":"3","bringToFront":true}""", """{"title":"x"}""", """{"title":"x"}""" })
            Assert.Equal(200, (await Post("/notify", json: json)).Status);
        Assert.Equal(["show a", "show b", "refresh a", "redraw a", "remove a Cancelled", "show a", "show ", "redraw "], recorder.Calls);
        Assert.Equal(["b", "a", ""], device.Store.Entries.Select(e => e.Key));
    }

    [Fact]
    public async Task PopupExpiresAndAResendExtendsIt()
    {
        await Post("/notify", json: """{"id":"a","duration":1}""");
        await Task.Delay(600);
        await Post("/notify", json: """{"id":"a","duration":1}""");
        await Task.Delay(700);
        Assert.Single(device.Store.Entries);
        Assert.True(await Eventually(() => device.Store.Entries.Count == 0));
        Assert.Equal("remove a Expired", recorder.Calls[^1]);
    }

    [Fact]
    public async Task CancelByIdWithoutIdAndAll()
    {
        foreach (var id in new[] { "\"a\"", "\"b\"", "null" }) await Post("/notify", json: $$"""{"id":{{id}},"duration":0}""");
        Assert.Equal(200, (await Post("/cancel", "id=nope")).Status);
        Assert.Equal(3, device.Store.Entries.Count);
        await Post("/cancel");
        Assert.Equal(["a", "b"], device.Store.Entries.Select(e => e.Key));
        await Post("/cancel", "all=true");
        Assert.Empty(device.Store.Entries);
    }

    [Fact]
    public async Task PairingPushesStateInOrder()
    {
        Assert.Equal(200, (await Post("/settings", "webhook=http://ha:8123/api/webhook/x")).Status);
        await Post("/notify", json: """{"id":"a"}""");
        await Post("/notify", json: """{"id":"a","title":"new"}""");
        await Post("/cancel", "id=a");
        Assert.True(await Eventually(() => { lock (inbox.Posts) return inbox.Posts.Count == 4; }));
        Assert.Equal(["settings", "popup_shown", "popup_replaced", "popup_removed"], inbox.Posts.Select(p => (string)p.Body["event"]!));
        Assert.True(await Eventually(() => (string?)device.State()["push"]!["lastEvent"] == "popup_removed"));
        var last = inbox.Posts[^1].Body;
        Assert.Equal(("PiPup", "cancelled", "a", false), ((string)last["app"]!, (string)last["reason"]!, (string)last["removedId"]!, (bool)last["visible"]!));
        Assert.Equal("1.5.0+win.0.1.0", (string)last["version"]!);
    }

    [Fact]
    public async Task OnlyThePairedAddressMayTalkToAPairedPc()
    {
        Assert.Equal(200, (await Post("/notify", json: "{}", from: "192.168.1.7")).Status);
        await Post("/settings", "webhook=http://ha:8123/x");
        Assert.Equal(403, (await Post("/notify", json: "{}", from: "192.168.1.7")).Status);
        Assert.Equal("192.168.1.7", device.BlockedAddress);
        Assert.Equal(200, (await Post("/notify", json: "{}")).Status);
        Assert.Equal(200, (await Post("/notify", json: "{}", from: "127.0.0.1")).Status);
        device.Trust("192.168.1.7");
        Assert.Equal(200, (await Post("/notify", json: "{}", from: "192.168.1.7")).Status);
        await Post("/settings", "webhook=");
        Assert.True(settings.TrustedAddresses.Count == 0 && !device.IsPaired);
    }

    [Fact]
    public async Task WebPagesAreRefused()
    {
        Assert.Equal(403, (await Post("/notify", json: "{}", headers: ("origin", "http://evil.example"))).Status);
        Assert.Empty(device.Store.Entries);
    }

    [Fact]
    public async Task SettingsNeverRevealTheWebhook()
    {
        Assert.Equal(400, (await Post("/settings", "webhook=ftp://x")).Status);
        var reply = await Post("/settings", "webhook=http://ha/secret");
        Assert.DoesNotContain("secret", Encoding.UTF8.GetString(reply.Body) + device.State().ToJsonString());
    }

    [Fact]
    public async Task ButtonReportsOnceAndCloses()
    {
        await Post("/notify", json: """{"id":"a","callback":"http://ha/cb?token=1","buttons":[{"id":"y","label":"Yes"},{"id":"n","label":"No","keepOpen":true}]}""");
        var buttons = device.Store.Entries[0].Props.Buttons;
        device.Press(buttons[1], "a");
        Assert.Single(device.Store.Entries);
        device.Press(buttons[0], "a");
        Assert.Empty(device.Store.Entries);
        Assert.Equal("remove a Button", recorder.Calls[^1]);
        Assert.Equal(["n", "y"], inbox.Posts.Select(p => (string)p.Body["button"]!).Order());
    }

    [Fact]
    public async Task PausedPopupsAreAcceptedButNotDrawn()
    {
        device.Store.IsPaused = true;
        Assert.Equal(200, (await Post("/notify", json: """{"id":"a"}""")).Status);
        Assert.Empty(recorder.Calls);
        Assert.Equal("a", (string)device.State()["lastPopup"]!["id"]!);
    }

    [Theory]
    [InlineData(1, 200), InlineData(70, 400)]
    public async Task PicturesAreMeasuredBeforeTheyAreShown(byte thousands, int status)
    {
        byte[] body = [.. "--B\r\nContent-Disposition: form-data; name=\"image\"; filename=\"s\"\r\n\r\n"u8, thousands, .. "\r\n--B--"u8];
        var reply = await device.Handle(new("POST", "/notify", new Dictionary<string, string>(),
            new Dictionary<string, string> { ["content-type"] = "multipart/form-data; boundary=B" }, body, "1.1.1.1"));
        Assert.Equal(status, reply.Status);
    }

    [Fact]
    public async Task Volume()
    {
        Assert.Equal(30, (int)(await Ask("/volume", "level=30")).Item2["level"]!);
        Assert.Equal(32, (int)(await Ask("/volume", "step=up")).Item2["level"]!);
        Assert.True((bool)(await Ask("/volume", "mute=toggle")).Item2["muted"]!);
        foreach (var bad in new[] { "", "level=101", "level=nan", "step=sideways", "level=1&mute=on" }) Assert.Equal(400, (await Ask("/volume", bad)).Item1);
        controls.Volume = controls.Volume! with { IsAdjustable = false };
        Assert.Equal(501, (await Ask("/volume", "level=30")).Item1);
        Assert.True((bool)device.State()["volume"]!["fixed"]!);
    }

    [Fact]
    public async Task DisplayAppsAndKeys()
    {
        Assert.True((bool)(await Ask("/power", "state=off")).Item2["reached"]!);
        Assert.True((bool)(await Ask("/launch", "package=com.x&uri=https://a.b/c")).Item2["woke"]!);
        foreach (var bad in new[] { "uri=FILE:///c:/x.exe", @"uri=C:\Windows\x.exe", @"uri=\\server\x.exe", "uri=shell:startup", "uri=nolink", "" })
            Assert.Equal(400, (await Ask("/launch", bad)).Item1);
        Assert.Equal(200, (await Ask("/key", "key=pause")).Item1);
        Assert.Equal(400, (await Ask("/key", "key=home")).Item1);
        Assert.Equal(["com.x https://a.b/c", "Pause"], controls.Done);
    }

    [Fact]
    public async Task NothingWithoutPermission()
    {
        controls.Allowed = false;
        foreach (var path in new[] { "/volume", "/power", "/apps", "/launch", "/key" })
            Assert.Equal(501, (await Ask(path, "state=off&level=0&package=x&key=play")).Item1);
        var state = device.State();
        Assert.True(state["power"] is null && state["control"] is null && state["volume"] is null);
        Assert.True(controls.IsDisplayOn && controls.Volume!.Level == 0.5 && controls.Done.Count == 0);
    }
}

public class PusherTests
{
    [Theory]
    [InlineData(500, 2), InlineData(404, 1), InlineData(200, 1)]
    public async Task RetriesServerErrorsOnceButNotRefusals(int status, int expected)
    {
        var inbox = new Inbox(status, status, status);
        new Pusher(inbox.Take, TimeSpan.FromMilliseconds(10)).Push(new("http://ha/x"), "e", "{}"u8.ToArray());
        await Task.Delay(300);
        Assert.Equal(expected, inbox.Posts.Count);
    }
}

public class ServerTests
{
    private static HttpServer Echo(int port) => new(port, r => Task.FromResult(
        Reply.Text(200, $"{r.RemoteAddress} {r.Body.Length} {r.Path} {string.Join(",", r.Query.Select(q => $"{q.Key}={q.Value}"))}")), onlyThisPc: true);

    [Fact]
    public async Task ServesOverARealSocketAndFallsBackWhenThePortIsTaken()
    {
        HttpServer a = Echo(47979), b = Echo(47979);
        int first = await a.Start(), second = await b.Start();
        try
        {
            Assert.True(second != first && second != 0);
            using var client = new HttpClient { BaseAddress = new($"http://127.0.0.1:{second}") };
            for (var i = 0; i < 3; i++)
            {
                var reply = await client.PostAsync("/cancel?id=front%20door&x=a+b&hook=http%3A%2F%2Fha%2Fx", new ByteArrayContent(new byte[200_000]));
                Assert.Equal("127.0.0.1 200000 /cancel id=front door,x=a b,hook=http://ha/x", await reply.Content.ReadAsStringAsync());
            }
            Assert.Equal(HttpStatusCode.RequestEntityTooLarge, (await client.PostAsync("/notify", new ByteArrayContent(new byte[300_000]))).StatusCode);
            var form = new MultipartFormDataContent { { new ByteArrayContent(new byte[300_000]), "image", "s.jpg" } };
            Assert.Equal(HttpStatusCode.OK, (await client.PostAsync("/notify", form)).StatusCode);
        }
        finally { await a.Stop(); await b.Stop(); }
    }

    [Fact]
    public void AddressesLookTheSameHoweverTheyArrive()
    {
        Assert.Equal("10.0.0.5", HttpServer.Normalized(IPAddress.Parse("::ffff:10.0.0.5")));
        Assert.Equal("fe80::1", HttpServer.Normalized(IPAddress.Parse("fe80::1%12")));
    }
}

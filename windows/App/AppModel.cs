using Microsoft.UI.Dispatching;
using Microsoft.Win32;

namespace PiPupDesktop;

internal enum Connection { Starting, Waiting, Connected, Failed }

/// <summary>Owns the device, its server and the popups, and tells the tray and the settings about them.</summary>
internal sealed class AppModel
{
    private readonly DispatcherQueue queue = DispatcherQueue.GetForCurrentThread();
    private readonly SystemWindow system;
    private readonly ScreenMonitor screen;
    private readonly PopupWindows windows;
    private readonly HttpServer server;
    private readonly Announcer? announcer = TestOverrides.Suite is null ? new() : null;
    private CancellationTokenSource? pause;

    public Preferences Preferences { get; } = Preferences.Load();
    public Device Device { get; }
    public Sounds Sounds { get; }
    public int? Port { get; private set; }
    public string? Failure { get; private set; }
    public DateTime? PausedUntil { get; private set; }
    /// <summary>Popups that were sent lately, newest first.</summary>
    public IReadOnlyList<PopupProps> Recent { get; private set; } = [];
    public event Action? Changed;

    public static string AppVersion => typeof(AppModel).Assembly.GetName().Version!.ToString(3);

    public AppModel(SystemWindow system)
    {
        this.system = system;
        screen = new(system);
        Device = new(Preferences, ThisPc(), AppVersion, Picture.Measure) { Controls = new PcControls(Preferences, system, screen) };
        Sounds = new(Preferences);
        windows = new(Preferences, Sounds, system);
        windows.CloseAsked += key => Device.Store.Remove(key, RemovalReason.Closed);
        windows.ButtonPressed += Device.Press;
        windows.MediaReported += Device.NoteMedia;
        windows.WakeWanted += screen.EndScreenSaver;
        Device.Store.Presenter = windows;
        Device.Changed += Refresh;
        screen.Changed += (on, dreaming) =>
        {
            Sounds.IsQuiet = !on;
            Device.SetScreen(on, dreaming);
        };
        server = new(TestOverrides.Port ?? HttpServer.DefaultPort, Handle, TestOverrides.Suite is not null);
    }

    private static HostInfo ThisPc()
    {
        using var bios = Registry.LocalMachine.OpenSubKey(@"HARDWARE\DESCRIPTION\System\BIOS");
        var version = Environment.OSVersion.Version;
        return new(Text("SystemProductName") ?? "PC", Text("SystemManufacturer") ?? "Unknown", $"11 ({version.Build})");

        // home-built PCs have placeholders there
        string? Text(string name) => bios?.GetValue(name) is string text && text.Trim() is { Length: > 0 } t
            && !t.Contains("O.E.M.", StringComparison.OrdinalIgnoreCase) && !t.StartsWith("System ", StringComparison.OrdinalIgnoreCase) ? t : null;
    }

    public async Task Start()
    {
        screen.Start();
        try { Port = await server.Start(); }
        catch (Exception e) { Failure = "The server could not start: " + e.Message; }
        await Announce();
        Device.AnnounceStart();
        Refresh();
    }

    public async Task Stop()
    {
        if (announcer is not null) await announcer.Stop();
        await server.Stop();
        Sounds.Close();
    }

    /// <summary>Requests arrive on any thread; everything else lives on this one.</summary>
    private Task<Reply> Handle(Request request)
    {
        var done = new TaskCompletionSource<Reply>(TaskCreationOptions.RunContinuationsAsynchronously);
        var queued = queue.TryEnqueue(async () =>
        {
            try
            {
#if DEBUG
                if (await TestHooks.Handle(request, windows, Preferences) is { } reply)
                {
                    done.SetResult(reply);
                    return;
                }
#endif
                done.SetResult(await Device.Handle(request));
            }
            catch (Exception e) { done.SetResult(Reply.Text(500, "PiPup-desktop had a problem: " + e.Message)); }
        });
        if (!queued) done.SetResult(Reply.Text(503, "PiPup-desktop is closing"));
        return done.Task;
    }

    private Task Announce() => announcer is null || Port is not { } port ? Task.CompletedTask
        : announcer.Announce(Preferences.DeviceId, Preferences.DeviceName, Device.Version, port);

    public Connection Connection => Failure is not null ? Connection.Failed : Port is null ? Connection.Starting
        : Device.IsPaired ? Connection.Connected : Connection.Waiting;

    public void Rename(string name)
    {
        name = name.Trim();
        if (name == "" || name == Preferences.DeviceName) return;
        Preferences.DeviceName = name;
        _ = Announce();
    }

    private void Refresh()
    {
        if (Device.Store.Last?.Props is { } last && !Equals(last, Recent.FirstOrDefault()))
            Recent = [.. Recent.Where(p => p.Id is null || p.Id != last.Id).Prepend(last).Take(8)];
        Changed?.Invoke();
    }

    // Actions

    public int PopupCount => Device.Store.Entries.Count;

    public void ResetPlacements() => windows.ResetPlacements();

    public void DismissAll() => Device.Store.RemoveAll(RemovalReason.Closed);

    public async void PauseUntil(DateTime end)
    {
        DismissAll();
        Device.Store.IsPaused = true;
        PausedUntil = end;
        pause?.Cancel();
        var stop = (pause = new()).Token;
        Changed?.Invoke();
        // checked each minute so a PC that slept through the end resumes when it wakes
        while (end - DateTime.Now is { Ticks: > 0 } left)
        {
            try { await Task.Delay(left < TimeSpan.FromMinutes(1) ? left : TimeSpan.FromMinutes(1), stop); }
            catch (OperationCanceledException) { return; }
        }
        EndPause();
    }

    public void EndPause()
    {
        pause?.Cancel();
        Device.Store.IsPaused = false;
        PausedUntil = null;
        Changed?.Invoke();
    }

    /// <summary>Shows a popup from the menu, even while popups are paused.</summary>
    public void ShowLocally(PopupProps popup)
    {
        var paused = Device.Store.IsPaused;
        Device.Store.IsPaused = false;
        Device.Store.Notify(popup);
        Device.Store.IsPaused = paused;
    }

    public void ShowTest() => ShowLocally(new()
    {
        Id = "pipup-test", Title = "PiPup-desktop is working", Message = "Popups from Home Assistant will appear like this.", Duration = 10,
    });

    public IEnumerable<MenuItem> Menu(Action settings, Action quit)
    {
        yield return new(Connection switch
        {
            Connection.Starting => "Starting…",
            Connection.Waiting => "Waiting for Home Assistant",
            Connection.Connected => "Connected to Home Assistant",
            _ => "Not running: see Settings",
        });
        if (Device.BlockedAddress is { } address) yield return new($"Allow requests from {address}…", () => ConfirmTrust(address));
        yield return new();
        yield return new("Dismiss all popups", DismissAll, PopupCount > 0);
        yield return new("Return popups to their places", ResetPlacements, Preferences.Placements.Count > 0 || PopupCount > 0);
        if (PausedUntil is { } until) yield return new($"Resume popups (paused until {until:t})", EndPause);
        else
            yield return new("Pause popups", Items:
            [
                new("For 30 minutes", () => PauseUntil(DateTime.Now.AddMinutes(30))),
                new("For 1 hour", () => PauseUntil(DateTime.Now.AddHours(1))),
                new("Until tomorrow", () => PauseUntil(DateTime.Today.AddDays(DateTime.Now.Hour < 6 ? 0 : 1).AddHours(6))),
            ]);
        yield return new("Recent popups", IsEnabled: Recent.Count > 0, Items: [.. Recent.Select(p => new MenuItem(NameOf(p), () => ShowLocally(p)))]);
        yield return new("Show test popup", ShowTest);
        yield return new();
        yield return new("Settings…", settings);
        yield return new("Quit PiPup-desktop", quit);
    }

    private static string NameOf(PopupProps popup)
    {
        var text = new[] { popup.Title, popup.Message, popup.Id }.FirstOrDefault(t => !string.IsNullOrEmpty(t)) ?? "Untitled popup";
        return text.Length > 40 ? text[..39] + "…" : text;
    }

    private void ConfirmTrust(string address)
    {
        const uint yesNo = 4, warning = 0x30, noIsDefault = 0x100;
        const int yes = 6;
        var answer = Native.MessageBoxW(system.Handle, $"Allow {address} to send popups?\n\nOnly allow this if it is your Home Assistant, "
            + "for example after its address changed.", "PiPup-desktop", yesNo | warning | noIsDefault);
        if (answer == yes) Device.Trust(address);
    }
}

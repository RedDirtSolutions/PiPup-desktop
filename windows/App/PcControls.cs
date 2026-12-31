using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using System.Text.RegularExpressions;
using Windows.Media.Control;
using Windows.System;

namespace PiPupDesktop;

/// <summary>Volume, display, apps and playback of this PC.</summary>
internal sealed partial class PcControls(Preferences preferences, SystemWindow window, ScreenMonitor screen) : IDeviceControls
{
    public bool AllowsVolume => preferences.AllowVolume;
    public bool AllowsDisplay => preferences.AllowDisplay;
    public bool AllowsApps => preferences.AllowApps;
    public bool AllowsPlayback => preferences.AllowPlayback;

    // Volume

    public SystemVolume? Volume
    {
        get
        {
            try
            {
                if (Output() is not { } output) return null;
                output.GetMasterVolumeLevelScalar(out var level);
                output.GetMute(out var muted);
                return new(level, muted, true);
            }
            catch (COMException) { return null; }  // unplugged just now
        }
    }

    public bool SetVolume(double level) => Change(o => o.SetMasterVolumeLevelScalar((float)level, default));
    public bool SetMuted(bool muted) => Change(o => o.SetMute(muted, default));

    private static bool Change(Action<IAudioEndpointVolume> change)
    {
        try
        {
            if (Output() is not { } output) return false;
            change(output);
            return true;
        }
        catch (COMException) { return false; }
    }

    private static IAudioEndpointVolume? Output()
    {
        const int render = 0, multimedia = 1, allContexts = 23;
        var devices = (IMMDeviceEnumerator)Activator.CreateInstance(Type.GetTypeFromCLSID(new("BCDE0395-E52F-467C-8E3D-C4579291692E"))!)!;
        if (devices.GetDefaultAudioEndpoint(render, multimedia, out var device) != 0) return null;
        device.Activate(typeof(IAudioEndpointVolume).GUID, allContexts, 0, out var volume);
        return (IAudioEndpointVolume)volume;
    }

    [ComImport, Guid("A95664D2-9614-4F35-A746-DE8DB63617E6"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IMMDeviceEnumerator
    {
        void EnumAudioEndpoints(int flow, int state, out nint devices);
        [PreserveSig] int GetDefaultAudioEndpoint(int flow, int role, out IMMDevice device);
    }

    [ComImport, Guid("D666063F-1587-4E43-81F1-B948E807363F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IMMDevice
    {
        void Activate(in Guid type, int context, nint options, [MarshalAs(UnmanagedType.IUnknown)] out object made);
    }

    [ComImport, Guid("5CDF2C82-841E-4546-9722-0CF74078229A"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IAudioEndpointVolume
    {
        void RegisterControlChangeNotify(nint notify);
        void UnregisterControlChangeNotify(nint notify);
        void GetChannelCount(out uint count);
        void SetMasterVolumeLevel(float decibel, in Guid context);
        void SetMasterVolumeLevelScalar(float level, in Guid context);
        void GetMasterVolumeLevel(out float decibel);
        void GetMasterVolumeLevelScalar(out float level);
        void SetChannelVolumeLevel(uint channel, float decibel, in Guid context);
        void SetChannelVolumeLevelScalar(uint channel, float level, in Guid context);
        void GetChannelVolumeLevel(uint channel, out float decibel);
        void GetChannelVolumeLevelScalar(uint channel, out float level);
        void SetMute([MarshalAs(UnmanagedType.Bool)] bool muted, in Guid context);
        void GetMute([MarshalAs(UnmanagedType.Bool)] out bool muted);
    }

    // Display

    public bool IsDisplayOn => screen.IsDisplayOn;

    public async Task<bool> SetDisplay(bool on)
    {
        const uint WM_SYSCOMMAND = 0x112, ES_DISPLAY_REQUIRED = 2, move = 1;
        const nint SC_MONITORPOWER = 0xF170, off = 2;
        if (on)
        {
            Native.SetThreadExecutionState(ES_DISPLAY_REQUIRED);
            // a sleeping display only wakes for input; this moves the pointer there and back
            var there = new Native.MouseInput { Dx = 1, Flags = move };
            var back = there with { Dx = -1 };
            if (!IsDisplayOn) Native.SendInput(2, [there, back], Marshal.SizeOf<Native.MouseInput>());
        }
        // a test must not blank the screen of whoever runs it
        else if (TestOverrides.Suite is null) Native.PostMessageW(window.Handle, WM_SYSCOMMAND, SC_MONITORPOWER, off);
        for (var i = 0; i < 30 && IsDisplayOn != on; i++) await Task.Delay(100);
        return IsDisplayOn == on;
    }

    // Apps

    /// <param name="ShellId">What Windows calls it.</param>
    /// <param name="Program">Path of the program, for an app that is one.</param>
    private sealed record App(InstalledApp Public, string ShellId, string? Program);

    public async Task<IReadOnlyList<InstalledApp>> InstalledApps() => [.. (await Apps()).Select(a => a.Public)];

    private static Task<List<App>> Apps()
    {
        var done = new TaskCompletionSource<List<App>>();
        // the shell answers on threads of this kind only, and slowly
        var thread = new Thread(() =>
        {
            try { done.SetResult(Installed()); }
            catch (Exception e) { done.SetException(e); }
        }) { IsBackground = true };
        thread.SetApartmentState(ApartmentState.STA);
        thread.Start();
        return done.Task;
    }

    /// <summary>What the Start menu shows, without help files, links and uninstallers.</summary>
    private static List<App> Installed()
    {
        dynamic shell = Activator.CreateInstance(Type.GetTypeFromProgID("Shell.Application")!)!;
        var found = new List<App>();
        foreach (var item in shell.NameSpace("shell:AppsFolder").Items())
        {
            string name = item.Name, id = item.Path;
            if (id.Contains("://") || NoApp().IsMatch(id) || name.Contains("uninstall", StringComparison.OrdinalIgnoreCase)) continue;
            var program = item.ExtendedProperty("System.Link.TargetParsingPath") as string;
            found.Add(new(new(PublicId(name, id), name), id, program));
        }
        return [.. found.OrderBy(a => a.Public.Name, StringComparer.CurrentCultureIgnoreCase)];
    }

    [GeneratedRegex(@"\.(txt|html?|chm|pdf|url|md|rtf|msc|ini|xml)$", RegexOptions.IgnoreCase)] private static partial Regex NoApp();
    [GeneratedRegex("[^A-Za-z0-9]+")] private static partial Regex NotPlain();

    /// <summary>The integration only takes letters, digits, dots and underscores, which few of Windows' own ids are made of.</summary>
    private static string PublicId(string name, string id)
    {
        var plain = NotPlain().Replace(name, "_").Trim('_');
        var hash = Convert.ToHexStringLower(SHA256.HashData(Encoding.UTF8.GetBytes(id.ToLowerInvariant())))[..6];
        return $"{(plain == "" ? "app" : plain[..Math.Min(60, plain.Length)])}.{hash}";
    }

    public async Task<string?> Open(string? app, Uri? link)
    {
        try
        {
            if (app is null) return link is null ? null : await Open(link, new());
            var found = (await Apps()).Find(a => app.Equals(a.Public.Id, StringComparison.OrdinalIgnoreCase)
                || app.Equals(a.Public.Name, StringComparison.CurrentCultureIgnoreCase) || app.Equals(a.ShellId, StringComparison.OrdinalIgnoreCase));
            if (found is null) return $"{app} is not installed";
            if (link is null) Process.Start(new ProcessStartInfo(@"shell:AppsFolder\" + found.ShellId) { UseShellExecute = true })?.Dispose();
            else if (found.ShellId.IndexOf('!') is > 0 and var end)
                return await Open(link, new() { TargetApplicationPackageFamilyName = found.ShellId[..end] });
            else if (found.Program is { } program && program.EndsWith(".exe", StringComparison.OrdinalIgnoreCase) && link.Scheme is "http" or "https")
                Process.Start(new ProcessStartInfo(program) { ArgumentList = { link.AbsoluteUri } })?.Dispose();
            else return $"{found.Public.Name} cannot be given a link";
            return null;
        }
        catch (Exception e) { return e.Message; }
    }

    private static async Task<string?> Open(Uri link, LauncherOptions options)
    {
        var none = $"no app opens {link.Scheme} links";
        if (await Launcher.QueryUriSupportAsync(link, LaunchQuerySupportType.Uri) != LaunchQuerySupportStatus.Available) return none;
        return await Launcher.LaunchUriAsync(link, options) ? null : "Windows did not open the link";
    }

    // Playback

    public async Task<bool> Send(PlaybackCommand command)
    {
        var sessions = await GlobalSystemMediaTransportControlsSessionManager.RequestAsync();
        if (sessions.GetCurrentSession() is not { } session) return false;
        return await (command switch
        {
            PlaybackCommand.Play => session.TryPlayAsync(),
            PlaybackCommand.Pause => session.TryPauseAsync(),
            PlaybackCommand.Stop => session.TryStopAsync(),
            PlaybackCommand.Next => session.TrySkipNextAsync(),
            PlaybackCommand.Previous => session.TrySkipPreviousAsync(),
            _ => session.TryTogglePlayPauseAsync(),
        });
    }
}

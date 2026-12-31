using System.ComponentModel;
using System.Runtime.CompilerServices;
using System.Text.Json;
using System.Text.Json.Serialization;
using Microsoft.Win32;

namespace PiPupDesktop;

internal enum Look { Native, Classic }

/// <summary>Lets the contract tests run a second copy with its own settings and port. Debug builds only.</summary>
internal static class TestOverrides
{
#if DEBUG
    public static string? Suite { get; } = Environment.GetEnvironmentVariable("PIPUP_TEST_SUITE");
    public static int? Port { get; } = int.TryParse(Environment.GetEnvironmentVariable("PIPUP_TEST_PORT"), out var port) ? port : null;
#else
    public static string? Suite => null;
    public static int? Port => null;
#endif
}

/// <summary>Settings, kept in a file that is written on every change.</summary>
internal sealed class Preferences : IDeviceSettings, INotifyPropertyChanged
{
    public const string MainScreen = "main", PointerScreen = "pointer";

    public static readonly string Folder = TestOverrides.Suite is { } suite
        ? Path.Combine(Path.GetTempPath(), suite)
        : Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "PiPup-desktop");
    private static readonly string FilePath = Path.Combine(Folder, "settings.json");
    private static readonly JsonSerializerOptions Options = new() { WriteIndented = true, Converters = { new JsonStringEnumConverter() } };

    private bool isReady;
    public event PropertyChangedEventHandler? PropertyChanged;

    /// <summary>Home Assistant recognises this PC by this id, so it must never change.</summary>
    public string DeviceId { get; init; } = Guid.NewGuid().ToString();
    public string DeviceName { get; set => Set(ref field, value); } = Environment.MachineName;
    public string? Webhook { get; set => Set(ref field, value); }
    public string? UpdateSource { get; set => Set(ref field, value); }
    public bool UpdateChecks { get; set => Set(ref field, value); } = true;
    public IReadOnlyList<string> TrustedAddresses { get; set => Set(ref field, value); } = [];
    public bool OnlyTrusted { get; set => Set(ref field, value); } = true;
    /// <summary>Multiplies the automatic fit-to-screen scale.</summary>
    public double SizeFactor { get; set => Set(ref field, value); } = 1;
    public Look Look { get; set => Set(ref field, value); }
    /// <summary><see cref="MainScreen"/>, <see cref="PointerScreen"/> or the id of one display.</summary>
    public string Screen { get; set => Set(ref field, value); } = MainScreen;
    public bool RememberPlacements { get; set => Set(ref field, value); } = true;
    /// <summary>Where popups were dragged to, by popup id.</summary>
    public IReadOnlyDictionary<string, Placement> Placements { get; set => Set(ref field, value); } = new Dictionary<string, Placement>();
    public bool MuteAll { get; set => Set(ref field, value); }
    /// <summary>Escape closes popups. Off by default, because the app in use then misses that key press.</summary>
    public bool EscapeDismisses { get; set => Set(ref field, value); }
    /// <summary>0 to 1, on top of the volume a popup asks for.</summary>
    public double SoundVolume { get; set => Set(ref field, value); } = 1;
    public double SpeechVolume { get; set => Set(ref field, value); } = 1;
    /// <summary>Name of a Windows sound, for popups that ask for the default chime.</summary>
    public string Chime { get; set => Set(ref field, value); } = "Windows Notify System Generic";
    /// <summary>Id of a voice; null follows the system setting.</summary>
    public string? Voice { get; set => Set(ref field, value); }
    // What Home Assistant may do to this PC. All off until switched on here.
    public bool AllowVolume { get; set => Set(ref field, value); }
    public bool AllowDisplay { get; set => Set(ref field, value); }
    public bool AllowApps { get; set => Set(ref field, value); }
    public bool AllowPlayback { get; set => Set(ref field, value); }
    public bool DidSetUp { get; set => Set(ref field, value); }

    private void Set<T>(ref T field, T value, [CallerMemberName] string name = "")
    {
        if (EqualityComparer<T>.Default.Equals(field, value)) return;
        field = value;
        if (!isReady) return;
        Save();
        PropertyChanged?.Invoke(this, new(name));
    }

    public static Preferences Load()
    {
        Preferences? loaded = null;
        try { loaded = JsonSerializer.Deserialize<Preferences>(File.ReadAllBytes(FilePath), Options); }
        catch (Exception e) when (e is FileNotFoundException or DirectoryNotFoundException) { }
        catch (JsonException) { File.Copy(FilePath, FilePath + ".damaged", true); }
        loaded ??= new();
        loaded.isReady = true;
        loaded.Save();  // keeps the new device id
        return loaded;
    }

    private void Save()
    {
        Directory.CreateDirectory(Folder);
        // a PC that loses power halfway keeps the old file
        File.WriteAllBytes(FilePath + ".new", JsonSerializer.SerializeToUtf8Bytes(this, Options));
        File.Move(FilePath + ".new", FilePath, true);
    }
}

/// <summary>Windows' list of programs that start when this person signs in.</summary>
internal static class OpenAtLogin
{
    private const string Run = @"Software\Microsoft\Windows\CurrentVersion\Run", Name = "PiPup-desktop",
        Approved = @"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

    public static bool IsOn
    {
        get
        {
            using var run = Registry.CurrentUser.OpenSubKey(Run);
            using var approved = Registry.CurrentUser.OpenSubKey(Approved);
            // Task Manager switches a program off by an odd first number
            return run?.GetValue(Name) is string && !(approved?.GetValue(Name) is byte[] { Length: > 0 } state && state[0] % 2 == 1);
        }
        set
        {
            using var run = Registry.CurrentUser.CreateSubKey(Run);
            if (!value)
            {
                run.DeleteValue(Name, false);
                return;
            }
            run.SetValue(Name, $"\"{Environment.ProcessPath}\"");
            using var approved = Registry.CurrentUser.OpenSubKey(Approved, true);
            approved?.DeleteValue(Name, false);
        }
    }
}

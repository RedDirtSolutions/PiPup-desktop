using System.Runtime.InteropServices.WindowsRuntime;
using Windows.Media.Core;
using Windows.Media.Playback;
using Windows.Media.SpeechSynthesis;

namespace PiPupDesktop;

/// <summary>Chimes, sound files and speech for popups. Sent sounds replace each other, as on the TV.</summary>
internal sealed class Sounds(Preferences preferences)
{
    private static readonly string ChimeFolder = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Windows), "Media");

    /// <summary>Names of the sounds Windows ships.</summary>
    public static readonly string[] Chimes = Directory.Exists(ChimeFolder)
        ? [.. Directory.EnumerateFiles(ChimeFolder, "*.wav").Select(f => Path.GetFileNameWithoutExtension(f)!).Order(StringComparer.CurrentCultureIgnoreCase)] : [];

    /// <summary>Test runs use the real engines at zero volume.</summary>
    private readonly bool silent = TestOverrides.Suite is not null;
    // made when first needed: they slow down starting and quitting
    private readonly Lazy<MediaPlayer> sounds = new(Player), speech = new(Player);
    private readonly Lazy<SpeechSynthesizer> speaker = new(() => new());
    private MediaPlayer Chimer => sounds.Value;
    private MediaPlayer Speaker => speech.Value;
    private CancellationTokenSource? speaking, playing;
    private string? owner;

    /// <summary>Nobody hears a popup they cannot see: set while the screen is off or locked.</summary>
    public bool IsQuiet { get; set; }

    private static MediaPlayer Player()
    {
        var made = new MediaPlayer { AutoPlay = true };
        made.CommandManager.IsEnabled = false;
        return made;
    }

    /// <summary>Everything a newly shown popup should be heard with.</summary>
    public void Announce(PopupProps props, string key)
    {
        var chimed = Task.CompletedTask;
        if (!string.IsNullOrEmpty(props.Sound)) chimed = Play(props.Sound, props.SoundVolume, key);
        Speak(props.Tts, props.TtsLanguage, key, chimed);
    }

    /// <summary>Returns when it is time to speak over it.</summary>
    private Task Play(string sound, double? volume, string key)
    {
        if (!IsAllowed) return Task.CompletedTask;
        playing?.Cancel();
        playing = new();
        owner = key;
        Chimer.Volume = silent ? 0 : Math.Clamp(volume ?? 1, 0, 1) * preferences.SoundVolume;
        Note($"sound {sound}");
        if (sound.Equals("default", StringComparison.OrdinalIgnoreCase))
        {
            var file = Path.Combine(ChimeFolder, preferences.Chime + ".wav");
            if (!File.Exists(file)) return Task.CompletedTask;
            var ended = new TaskCompletionSource();
            void End(MediaPlayer sender, object e)
            {
                Chimer.MediaEnded -= End;
                ended.TrySetResult();
            }
            Chimer.MediaEnded += End;
            Chimer.Source = MediaSource.CreateFromUri(new(file));
            return Task.WhenAny(ended.Task, Task.Delay(1500));
        }
        _ = Open(sound, playing.Token);
        return Task.CompletedTask;
    }

    private async Task Open(string sound, CancellationToken stop)
    {
        if (Web.Address(sound) is not { } address)
        {
            Note("error not a sound address");
            return;
        }
        if (address.User is null)
        {
            Chimer.Source = MediaSource.CreateFromUri(address.Url);
            return;
        }
        // Windows' player cannot log in
        if (await Web.Fetch(sound) is not { } data || stop.IsCancellationRequested) return;
        var stream = new global::Windows.Storage.Streams.InMemoryRandomAccessStream();
        await stream.WriteAsync(data.AsBuffer());
        stream.Seek(0);
        if (!stop.IsCancellationRequested) Chimer.Source = MediaSource.CreateFromStream(stream, "");
    }

    public async void Speak(string? text, string? language, string key, Task? after = null)
    {
        text = text?.Trim();
        if (!IsAllowed || string.IsNullOrEmpty(text)) return;
        speaking?.Cancel();
        var stop = (speaking = new()).Token;
        if (speech.IsValueCreated) Speaker.Source = null;
        owner = key;
        var chosen = VoiceFor(language);
        Note($"speech {chosen?.Language} {text}");
        if (chosen is null) return;  // a Windows without any voice
        IsSpeaking = true;
        try
        {
            if (after is not null) await after;
            if (stop.IsCancellationRequested) return;
            speaker.Value.Voice = chosen;
            var spoken = await speaker.Value.SynthesizeTextToStreamAsync(text);
            if (stop.IsCancellationRequested) return;
            Speaker.Volume = silent ? 0 : preferences.SpeechVolume;
            Speaker.Source = MediaSource.CreateFromStream(spoken, spoken.ContentType);
        }
        catch (Exception e) { Note("error " + e.Message); }
    }

    /// <summary>The person closed this popup, so they have heard enough of it.</summary>
    public void Stop(string key) { if (owner == key) StopAll(); }

    public void StopAll()
    {
        if (owner is null) return;
        owner = null;
        speaking?.Cancel();
        playing?.Cancel();
        if (sounds.IsValueCreated) Chimer.Source = null;
        if (speech.IsValueCreated) Speaker.Source = null;
        IsSpeaking = false;
        Note("stopped");
    }

    public void Close()
    {
        StopAll();
        if (sounds.IsValueCreated) Chimer.Dispose();
        if (speech.IsValueCreated) Speaker.Dispose();
        if (speaker.IsValueCreated) speaker.Value.Dispose();
    }

    public void PlayChime() => _ = Play("default", null, "");

    private bool IsAllowed => !preferences.MuteAll && !IsQuiet;

    /// <summary>The chosen voice, unless the sender asks for a language it does not speak.</summary>
    private VoiceInformation? VoiceFor(string? language)
    {
        var voices = SpeechSynthesizer.AllVoices;
        var chosen = voices.FirstOrDefault(v => v.Id == preferences.Voice) ?? SpeechSynthesizer.DefaultVoice;
        if (string.IsNullOrEmpty(language)) return chosen;
        language = language.Replace('_', '-');
        var spoken = language.Split('-')[0] + "-";
        bool Speaks(VoiceInformation v) => (v.Language + "-").StartsWith(spoken, StringComparison.OrdinalIgnoreCase);
        if (chosen is not null && Speaks(chosen) && preferences.Voice is not null) return chosen;
        return voices.FirstOrDefault(v => v.Language.Equals(language, StringComparison.OrdinalIgnoreCase))
            ?? (chosen is not null && Speaks(chosen) ? chosen : voices.FirstOrDefault(Speaks)) ?? chosen;
    }

    private bool IsSpeaking { get; set; }

#if DEBUG
    public List<string> Log { get; } = [];
    public bool Speaking => IsSpeaking;
    private void Note(string what) { if (silent) Log.Add(what); }
#else
    private static void Note(string what) { }
#endif
}

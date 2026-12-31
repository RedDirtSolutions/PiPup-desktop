using System.Runtime.InteropServices;
using System.Runtime.InteropServices.WindowsRuntime;
using System.Threading.Channels;
using Microsoft.UI.Xaml;
using Windows.Media.Core;
using Windows.Media.MediaProperties;
using Windows.Media.Playback;

namespace PiPupDesktop;

/// <summary>A camera's RTSP stream. A small FFmpeg build receives it, Windows decodes and shows it.</summary>
internal sealed class RtspPlayer : MediaEngine
{
    private readonly VideoMedia media;
    private readonly MediaPlayer picture = LiveTrack.Player(), sound = LiveTrack.Player();
    private readonly VideoSurface surface;
    private readonly Backoff backoff = new();
    private readonly CancellationTokenSource stopped = new();
    private volatile RtspSession? session;
    private Size2 shown;

    public override FrameworkElement View => surface.View;

    public RtspPlayer(VideoMedia media, bool muted)
    {
        this.media = media;
        sound.IsMuted = muted;
        picture.IsMuted = true;
        surface = new(picture);
        surface.Drawn += size =>
        {
            // the last pictures of a connection that broke do not mean that all is well
            if (session is null || size == shown) return;
            shown = size;
            OnUi(() =>
            {
                backoff.Reset();
                Playing?.Invoke(size);
            });
        };
        picture.MediaFailed += (_, _) => session?.CannotDecode();
    }

    private void OnUi(Action action) => Queue.TryEnqueue(() => { if (!stopped.IsCancellationRequested) action(); });

    public override void Start()
    {
        if (stopped.IsCancellationRequested) return;
        // 100 ms is the least Windows' player needs to show every picture
        var lead = Math.Clamp(media.BufferMs ?? 150, 100, 10_000) / 1000.0;
        session = new(media.Uri, lead, picture, sound) { SoundFound = () => OnUi(() => SoundFound?.Invoke()) };
        session.Ended = (reason, again) => OnUi(() => End(reason, again));
        session.Run();
    }

    private async void End(string reason, bool again)
    {
        session = null;
        shown = default;
        Failed?.Invoke(reason);
        if (!again) return;
        try { await Task.Delay(backoff.Next(), stopped.Token); }
        catch (OperationCanceledException) { return; }
        Start();
    }

    public override void Stop()
    {
        stopped.Cancel();
        session?.Cancel();
        surface.Stop();
        foreach (var player in new[] { picture, sound })
        {
            player.Source = null;
            player.Dispose();
        }
    }

    public override void SetMuted(bool muted) => sound.IsMuted = muted;
    public override void Round(CornerRadius corners) => surface.Round(corners);
}

/// <summary>One connection, from opening it to its end, on a thread of its own.</summary>
/// <param name="lead">Seconds a picture waits before it is shown, to even out the network.</param>
internal sealed class RtspSession(string url, double lead, MediaPlayer picture, MediaPlayer sound)
{
    private readonly object gate = new();
    private nint reader;
    private bool cancelled, cannotDecode;

    public Action? SoundFound;
    /// <summary>Why it ended, and whether trying again makes sense. Not called when cancelled.</summary>
    public Action<string, bool>? Ended;

    public void Cancel()
    {
        lock (gate)
        {
            cancelled = true;
            if (reader != 0) RtspReader.rtsp_cancel(reader);
        }
    }

    public void CannotDecode()
    {
        lock (gate)
        {
            if (cancelled) return;
            cannotDecode = true;
            if (reader != 0) RtspReader.rtsp_cancel(reader);
        }
    }

    public void Run() => new Thread(() =>
    {
        (string, bool)? end;
        var r = RtspReader.rtsp_create();
        lock (gate) reader = r;
        try { end = cancelled ? null : Play(r); }
        catch (Exception e) when (e is ObjectDisposedException or InvalidOperationException or COMException) { end = ("the video cannot be played", true); }
        // from here on nobody else may touch the reader
        lock (gate) reader = 0;
        RtspReader.rtsp_close(r);
        if (end is var (reason, again) && !cancelled) Ended?.Invoke(reason, again);
    }) { IsBackground = true, Name = "PiPup-desktop camera" }.Start();

    /// <summary>Returns why it ended; null when cancelled.</summary>
    private (string, bool)? Play(nint r)
    {
        RtspReader.Track track = default;
        var (opened, message) = RtspReader.Open(r, url);
        if (opened != RtspReader.Result.Ok) return End(opened, message == "" ? "the camera cannot be reached" : message);
        track = RtspReader.rtsp_video(r);
        var audio = RtspReader.rtsp_audio(r);
        var isHevc = track.Codec == RtspReader.Codec.Hevc;
        var setup = track.SetupBytes;

        using var video = LiveTrack.Video(picture, isHevc, lead);
        using var voice = LiveTrack.Sound(sound, audio, lead);
        if (voice is not null) SoundFound?.Invoke();
        var unpack = audio.Codec == RtspReader.Codec.Aac ? CameraVideo.AacHeader(audio.SetupBytes) : null;

        bool waiting = true;
        double last = 0;
        while (true)
        {
            var result = RtspReader.Read(r, out var packet);
            if (result != RtspReader.Result.Ok) return End(result, "the camera stopped sending");
            if (packet.Data.Length == 0) continue;
            if (!packet.IsVideo)
            {
                if (voice is null || waiting || packet.Seconds < 0) continue;
                if (sound.IsMuted) voice.Pause();
                else voice.Add(audio.Codec switch
                {
                    RtspReader.Codec.Aac => unpack!(packet.Data),
                    var g711 => MemoryMarshal.AsBytes<short>(G711.Decode(packet.Data, g711 == RtspReader.Codec.ALaw)).ToArray(),
                }, packet.Seconds, true);
                continue;
            }
            var isKeyframe = CameraVideo.IsKeyframe(packet.Data, isHevc);
            if (waiting && !isKeyframe) continue;
            // some cameras describe the picture only once, when the connection opens
            var data = isKeyframe ? CameraVideo.WithSetup(packet.Data, setup, isHevc) : packet.Data;
            var time = packet.Seconds >= 0 ? packet.Seconds : waiting ? 0 : last + 0.04;
            waiting = false;
            last = time;
            if (!video.Add(data, time, isKeyframe)) waiting = true;
        }

        (string, bool)? End(RtspReader.Result why, string words) => why switch
        {
            RtspReader.Result.Cancelled => !cannotDecode ? null
                : (track.Codec == RtspReader.Codec.Hevc
                    ? "Windows cannot decode this H.265 camera; install HEVC Video Extensions from the Microsoft Store, or use its H.264 stream"
                    : "Windows cannot decode this camera", false),
            // never retried: cameras lock an address out after a few failed logins
            RtspReader.Result.LoginRefused => ("the camera refused the login", false),
            _ => (words, true),
        };
    }
}

/// <summary>Feeds one track of a live camera to a player, following the camera's clock.</summary>
internal sealed class LiveTrack : IDisposable
{
    private const int MostWaiting = 250;

    private readonly MediaPlayer player;
    private readonly double lead;
    private readonly Channel<MediaStreamSample> samples = Channel.CreateUnbounded<MediaStreamSample>();
    private double first = double.NaN, shift;
    private bool wasPaused;

    private LiveTrack(MediaPlayer player, IMediaStreamDescriptor descriptor, double lead)
    {
        this.player = player;
        this.lead = lead;
        var source = new MediaStreamSource(descriptor) { IsLive = true, BufferTime = TimeSpan.Zero, CanSeek = false };
        source.SampleRequested += async (_, e) =>
        {
            var hold = e.Request.GetDeferral();
            // no sample at all tells the player that the stream has ended
            try { e.Request.Sample = await samples.Reader.ReadAsync(); }
            catch (ChannelClosedException) { }
            finally { hold.Complete(); }
        };
        player.Source = MediaSource.CreateFromMediaStreamSource(source);
    }

    public static MediaPlayer Player()
    {
        var made = new MediaPlayer { RealTimePlayback = true, AutoPlay = true };
        made.CommandManager.IsEnabled = false;
        return made;
    }

    public static LiveTrack Video(MediaPlayer player, bool isHevc, double lead)
    {
        var format = isHevc ? VideoEncodingProperties.CreateHevc() : VideoEncodingProperties.CreateH264();
        // Windows wants a size to begin with; the stream itself says the real one
        (format.Width, format.Height) = (1920, 1080);
        return new(player, new VideoStreamDescriptor(format), lead);
    }

    /// <summary>Null when the camera has no sound that Windows knows.</summary>
    public static LiveTrack? Sound(MediaPlayer player, RtspReader.Track track, double lead)
    {
        uint rate = (uint)(track.SampleRate > 0 ? track.SampleRate : 8000), channels = (uint)Math.Max(1, track.Channels);
        AudioEncodingProperties format;
        switch (track.Codec)
        {
            case RtspReader.Codec.Aac when CameraVideo.AacHeader(track.SetupBytes) is not null:
                format = AudioEncodingProperties.CreateAacAdts(rate, channels, 0);
                break;
            case RtspReader.Codec.MuLaw or RtspReader.Codec.ALaw: format = AudioEncodingProperties.CreatePcm(rate, channels, 16); break;
            default: return null;
        }
        return new(player, new AudioStreamDescriptor(format), lead);
    }

    /// <summary>False when the player has fallen so far behind that it has to start again at a key frame.</summary>
    public bool Add(byte[] data, double seconds, bool isKeyframe)
    {
        if (samples.Reader.Count > MostWaiting)
        {
            while (samples.Reader.TryRead(out _)) { }
            return false;
        }
        if (double.IsNaN(first)) first = seconds;
        var at = seconds - first;
        if (at > 0 || wasPaused)
        {
            // Windows drops pictures that come too late, so stamp them a little ahead of its own clock. Begin
            // again when one would come too late, or when the camera's time jumped.
            var ahead = at + shift - player.PlaybackSession.Position.TotalSeconds;
            if (ahead < lead / 4 || ahead > lead + 2 || wasPaused) shift += lead - ahead;
        }
        wasPaused = false;
        var sample = MediaStreamSample.CreateFromBuffer(data.AsBuffer(), TimeSpan.FromSeconds(Math.Max(0, at + shift)));
        sample.KeyFrame = isKeyframe;
        samples.Writer.TryWrite(sample);
        return true;
    }

    /// <summary>Muted sound is not kept, or it would all be heard later.</summary>
    public void Pause() => wasPaused = true;

    public void Dispose() => samples.Writer.TryComplete();
}

/// <summary>RTSPReader.dll, built from ../macos/rtsp/rtsp_reader.c.</summary>
internal static unsafe class RtspReader
{
    private const string Library = "RTSPReader";

    public enum Codec { Unknown, H264, Hevc, Aac, MuLaw, ALaw }
    public enum Result { Ok = 0, Failed = -1, LoginRefused = -2, Cancelled = -3, Ended = -4 }

    [StructLayout(LayoutKind.Sequential)]
    public struct Track
    {
        public Codec Codec;
        public int SampleRate, Channels;
        private readonly byte* setup;
        private readonly int setupSize;
        public readonly byte[] SetupBytes => new ReadOnlySpan<byte>(setup, setup is null ? 0 : setupSize).ToArray();
    }

    [StructLayout(LayoutKind.Sequential)] private struct RawPacket { public int IsVideo; public byte* Data; public int Size; public double Seconds; }

    /// <param name="Seconds">Negative when the camera gave no time.</param>
    public readonly record struct Packet(bool IsVideo, byte[] Data, double Seconds);

    [DllImport(Library)] public static extern nint rtsp_create();
    [DllImport(Library)] private static extern Result rtsp_open(nint reader, [MarshalAs(UnmanagedType.LPUTF8Str)] string url, int audio, int timeoutMs, byte* error, int errorSize);
    [DllImport(Library)] public static extern Track rtsp_video(nint reader);
    [DllImport(Library)] public static extern Track rtsp_audio(nint reader);
    [DllImport(Library)] private static extern Result rtsp_read(nint reader, out RawPacket packet);
    /// <summary>Makes a running open or read return soon. Safe from any thread.</summary>
    [DllImport(Library)] public static extern void rtsp_cancel(nint reader);
    [DllImport(Library)] public static extern void rtsp_close(nint reader);

    public static (Result, string) Open(nint reader, string url)
    {
        var error = stackalloc byte[200];
        *error = 0;
        var result = rtsp_open(reader, url, 1, 8000, error, 200);
        return (result, Marshal.PtrToStringUTF8((nint)error) ?? "");
    }

    public static Result Read(nint reader, out Packet packet)
    {
        var result = rtsp_read(reader, out var raw);
        packet = result != Result.Ok ? default : new(raw.IsVideo != 0, new ReadOnlySpan<byte>(raw.Data, raw.Data is null ? 0 : raw.Size).ToArray(), raw.Seconds);
        return result;
    }
}

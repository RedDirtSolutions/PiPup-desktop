using System.Runtime.InteropServices.WindowsRuntime;
using Microsoft.Graphics.Canvas;
using Microsoft.Graphics.Canvas.Geometry;
using Microsoft.Graphics.Canvas.UI.Xaml;
using Microsoft.UI.Xaml;
using Windows.Graphics.DirectX;
using Windows.Media.Core;
using Windows.Media.Playback;

namespace PiPupDesktop;

/// <summary>
/// Draws the pictures of a player. The ready-made element for that cannot have round corners, so this copies
/// each picture onto a surface of its own.
/// </summary>
internal sealed class VideoSurface
{
    private readonly CanvasSwapChainPanel panel = new();
    private readonly object gate = new();
    private readonly MediaPlayer player;
    private CanvasSwapChain? chain;
    private CanvasRenderTarget? picture;
    private CornerRadius corners;
    private bool stopped;

    public FrameworkElement View => panel;
    /// <summary>A picture is on screen; its size. Called on any thread.</summary>
    public event Action<Size2>? Drawn;

    public VideoSurface(MediaPlayer player)
    {
        this.player = player;
        player.IsVideoFrameServerEnabled = true;
        player.VideoFrameAvailable += (_, _) => Draw(true);
        panel.SizeChanged += (_, _) => Resize();
        panel.Loaded += (_, _) => Resize();
    }

    public void Round(CornerRadius corners)
    {
        lock (gate) this.corners = corners;
        Task.Run(() => Draw(false));
    }

    public void Stop()
    {
        lock (gate)
        {
            stopped = true;
            panel.SwapChain = null;
            chain?.Dispose();
            picture?.Dispose();
        }
    }

    private void Resize()
    {
        if (panel.XamlRoot is null || panel.ActualWidth < 1 || panel.ActualHeight < 1) return;
        var dpi = (float)(96 * panel.XamlRoot.RasterizationScale);
        lock (gate)
        {
            if (stopped) return;
            float width = (float)panel.ActualWidth, height = (float)panel.ActualHeight;
            if (chain is null)
                panel.SwapChain = chain = new(CanvasDevice.GetSharedDevice(), width, height, dpi, DirectXPixelFormat.B8G8R8A8UIntNormalized, 2,
                                              CanvasAlphaMode.Premultiplied);
            else chain.ResizeBuffers(width, height, dpi);
        }
        // the last picture, at the new size
        Task.Run(() => Draw(false));
    }

    private void Draw(bool isNew)
    {
        Size2 size;
        lock (gate)
        {
            if (stopped || chain is null) return;
            try
            {
                double width = player.PlaybackSession.NaturalVideoWidth, height = player.PlaybackSession.NaturalVideoHeight;
                if (isNew && width > 0 && height > 0)
                {
                    var wide = Math.Min(1, Math.Max(chain.SizeInPixels.Width / width, chain.SizeInPixels.Height / height));
                    float w = (float)Math.Ceiling(width * wide), h = (float)Math.Ceiling(height * wide);
                    if (picture is null || picture.Size.Width != w || picture.Size.Height != h)
                    {
                        picture?.Dispose();
                        picture = new(chain, w, h, 96);
                    }
                    player.CopyFrameToVideoSurface(picture);
                }
                if (picture is null) return;
                size = new(width, height);
                Paint(chain, picture);
            }
            catch (Exception e) when (chain.Device.IsDeviceLost(e.HResult) || e is ObjectDisposedException)
            {
                // the graphics driver restarted: begin again with a new device
                chain = null;
                picture = null;
                panel.DispatcherQueue.TryEnqueue(Resize);
                return;
            }
        }
        if (isNew && size.Width > 0) Drawn?.Invoke(size);
    }

    private void Paint(CanvasSwapChain chain, CanvasRenderTarget picture)
    {
        double w = chain.Size.Width, h = chain.Size.Height, fit = Math.Min(w / picture.Size.Width, h / picture.Size.Height);
        double pw = picture.Size.Width * fit, ph = picture.Size.Height * fit;
        using (var drawing = chain.CreateDrawingSession(global::Windows.UI.Color.FromArgb(0, 0, 0, 0)))
        using (var shape = Shape(chain, w, h))
        using (drawing.CreateLayer(1, shape))
            drawing.DrawImage(picture, new global::Windows.Foundation.Rect((w - pw) / 2, (h - ph) / 2, pw, ph), picture.Bounds, 1, CanvasImageInterpolation.HighQualityCubic);
        chain.Present(0);
    }

    /// <summary>Round at the top and, unless there is text below the picture, at the bottom.</summary>
    private CanvasGeometry Shape(CanvasSwapChain chain, double w, double h)
    {
        var radius = (float)corners.TopLeft;
        var below = corners.BottomLeft < corners.TopLeft ? radius : 0;
        return CanvasGeometry.CreateRoundedRectangle(chain, 0, 0, (float)w, (float)h + below, radius, radius);
    }
}

/// <summary>HLS and MP4 through Windows' own player. Reopens a live stream that breaks or stalls.</summary>
internal sealed class VideoPlayer : MediaEngine
{
    private readonly VideoMedia media;
    private readonly MediaPlayer player = new() { AutoPlay = true };
    private readonly VideoSurface surface;
    private readonly Backoff backoff = new();
    private readonly CancellationTokenSource stopped = new();
    private bool retrying;

    public override FrameworkElement View => surface.View;

    public VideoPlayer(VideoMedia media, bool muted)
    {
        this.media = media;
        player.IsMuted = muted;
        // a camera is no music player for the media keys
        player.CommandManager.IsEnabled = false;
        surface = new(player);
        Size2 shown = default;
        var announced = false;
        surface.Drawn += size =>
        {
            if (announced && size == shown) return;
            (announced, shown) = (true, size);
            OnUi(() =>
            {
                backoff.Reset();
                Playing?.Invoke(size);
            });
        };
        player.MediaFailed += (_, e) =>
        {
            announced = false;
            var reason = e.Error switch
            {
                MediaPlayerError.NetworkError => "the video cannot be reached",
                MediaPlayerError.DecodingError => "the video cannot be decoded",
                MediaPlayerError.SourceNotSupported => "Windows cannot play this video",
                _ => string.IsNullOrWhiteSpace(e.ErrorMessage) ? "the video cannot be played" : e.ErrorMessage,
            };
            OnUi(() => Broke(reason));
        };
    }

    private void OnUi(Action action) => Queue.TryEnqueue(() => { if (!stopped.IsCancellationRequested) action(); });

    public override void Start()
    {
        _ = Open();
        _ = Watch();
    }

    public override void Stop()
    {
        stopped.Cancel();
        player.Source = null;
        surface.Stop();
        player.Dispose();
    }

    public override void SetMuted(bool muted) => player.IsMuted = muted;
    public override void Round(CornerRadius corners) => surface.Round(corners);

    private async Task Open()
    {
        if (Web.Address(media.Uri) is not { } address)
        {
            Failed?.Invoke("this address cannot be played");
            return;
        }
        MediaSource source;
        if (address.User is null) source = MediaSource.CreateFromUri(address.Url);
        else
        {
            // Windows' player cannot log in, so the clip is fetched for it
            if (await Web.Fetch(media.Uri) is not { } data)
            {
                if (!stopped.IsCancellationRequested) Broke("the video cannot be reached");
                return;
            }
            var stream = new global::Windows.Storage.Streams.InMemoryRandomAccessStream();
            await stream.WriteAsync(data.AsBuffer());
            stream.Seek(0);
            source = MediaSource.CreateFromStream(stream, "");
        }
        if (stopped.IsCancellationRequested) return;
        var item = new MediaPlaybackItem(source);
        item.AudioTracksChanged += (i, _) => { if (i.AudioTracks.Count > 0) OnUi(() => SoundFound?.Invoke()); };
        player.Source = item;
    }

    private async void Broke(string reason)
    {
        if (retrying) return;
        retrying = true;
        Failed?.Invoke(reason);
        try { await Task.Delay(backoff.Next(), stopped.Token); }
        catch (OperationCanceledException) { return; }
        retrying = false;
        await Open();
    }

    /// <summary>A live stream can stop without an error. A file that has ended is left on its last frame.</summary>
    private async Task Watch()
    {
        var last = TimeSpan.MinValue;
        var still = 0;
        while (true)
        {
            try { await Task.Delay(2000, stopped.Token); }
            catch (OperationCanceledException) { return; }
            var session = player.PlaybackSession;
            if (retrying || session.PlaybackState is MediaPlaybackState.None or MediaPlaybackState.Opening) continue;
            var isLive = session.NaturalDuration == TimeSpan.Zero || session.NaturalDuration == TimeSpan.MaxValue || !session.CanSeek;
            still = isLive && session.Position == last ? still + 1 : 0;
            last = session.Position;
            if (still < 5) continue;
            still = 0;
            Broke("the stream stopped");
        }
    }
}

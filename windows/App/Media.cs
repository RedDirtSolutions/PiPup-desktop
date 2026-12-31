using System.Diagnostics;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;

namespace PiPupDesktop;

/// <summary>Plays one kind of stream into an element. Everything here happens on the UI thread.</summary>
internal abstract class MediaEngine
{
    public abstract FrameworkElement View { get; }
    public abstract void Start();
    public abstract void Stop();
    /// <summary>Until then, the window it is in has to stay.</summary>
    public virtual Task Finished => Task.CompletedTask;
    public abstract void SetMuted(bool muted);
    /// <summary>Gives the picture round corners, which video does not get from the element around it.</summary>
    public abstract void Round(CornerRadius corners);

    protected DispatcherQueue Queue { get; } = DispatcherQueue.GetForCurrentThread();

    /// <summary>A picture is showing; its size when known.</summary>
    public Action<Size2?>? Playing;
    public Action<string>? Failed;
    public Action? SoundFound;
}

/// <summary>The picture area of one popup: which stream, its poster, and how it is doing.</summary>
internal sealed class MediaModel
{
    private readonly long createdAt = Stopwatch.GetTimestamp();
    private readonly CancellationTokenSource stopped = new();

    public Media Media { get; }
    public MediaEngine? Engine { get; }
    /// <summary>Size of the stream's picture as it should look, once known.</summary>
    public Size2? PictureSize { get; private set; }
    public Picture? Picture { get; private set; }
    public Picture? Poster { get; private set; }
    public bool IsPlaying { get; private set; }
    public string? Problem { get; private set; }
    public bool HasSound { get; private set; }
    public bool IsMuted { get; private set; }

    /// <summary>Anything above changed.</summary>
    public event Action? Changed;
    public event Action<int>? FirstFrame;
    public event Action<string>? Failed;

    public MediaModel(Media media, bool muteAll)
    {
        Media = media;
        IsMuted = muteAll || (media.Muted ?? true);
        switch (media)
        {
            case WhepMedia s:
                Engine = new CameraPage([new(s.Uri, null, null)], 1, 0, IsMuted, s.Transparent);
                HasSound = true;
                break;
            case GridMedia { Tiles.Count: > 0 } g:
                Engine = new CameraPage([.. g.Tiles.Select(t => g.Labels ? t : t with { Label = null })], g.Columns, g.Gap, IsMuted, false);
                break;
            case WebMedia s: Engine = new WebPage(s, IsMuted); break;
            case VideoMedia s:
                var isRtsp = s.Uri.StartsWith("rtsp://", StringComparison.OrdinalIgnoreCase) || s.Uri.StartsWith("rtsps://", StringComparison.OrdinalIgnoreCase);
                Engine = isRtsp ? new RtspPlayer(s, IsMuted) : new VideoPlayer(s, IsMuted);
                break;
        }
        if (Engine is null) return;
        Engine.Playing = OnPlaying;
        Engine.Failed = OnFailed;
        Engine.SoundFound = () => { HasSound = true; Changed?.Invoke(); };
    }

    public void Start()
    {
        Engine?.Start();
        _ = Media switch
        {
            ImageMedia i => Load(() => Picture.Fetch(i.Uri), p => Picture = p, "the picture could not be loaded"),
            UploadMedia u => Load(() => Picture.Decode(u.Data), p => Picture = p, "the picture could not be read"),
            StreamMedia { Poster: { Length: > 0 } poster } => Load(() => Picture.Fetch(poster), p => Poster = p, null),
            _ => Task.CompletedTask,
        };
    }

    public void Stop()
    {
        stopped.Cancel();
        Engine?.Stop();
        Changed = null;
    }

    public Task Finished => Engine?.Finished ?? Task.CompletedTask;

    public void ToggleMute()
    {
        IsMuted = !IsMuted;
        Engine?.SetMuted(IsMuted);
        Changed?.Invoke();
    }

    /// <summary>What the sender asked for, unless everything is muted.</summary>
    public void Follow(bool muteAll)
    {
        if ((muteAll || (Media.Muted ?? true)) != IsMuted) ToggleMute();
    }

    private async Task Load(Func<Task<Picture?>> load, Action<Picture> use, string? failure)
    {
        // a camera that is waking up often answers the second time
        foreach (var delay in new[] { 0, 1, 3 })
        {
            await Task.Delay(delay * 1000);
            if (stopped.IsCancellationRequested) return;
            if (await load() is not { } picture) continue;
            if (stopped.IsCancellationRequested) return;
            use(picture);
            Changed?.Invoke();
            return;
        }
        if (failure is not null) OnFailed(failure);
    }

    private void OnPlaying(Size2? size)
    {
        if (stopped.IsCancellationRequested) return;
        if (size is { Width: > 0, Height: > 0 }) PictureSize = size;
        Problem = null;
        var first = !IsPlaying;
        IsPlaying = true;
        Changed?.Invoke();
        if (first) FirstFrame?.Invoke((int)Stopwatch.GetElapsedTime(createdAt).TotalMilliseconds);
    }

    private void OnFailed(string message)
    {
        if (stopped.IsCancellationRequested) return;
        Problem = message;
        Changed?.Invoke();
        Failed?.Invoke(message);
    }

    /// <summary>The picture area in the sender's pixels. <paramref name="room"/> is the most there is.</summary>
    public Size2 BoxFor(Size2 room)
    {
        // without a fit mode the poster gives the area its shape, as on the TV
        double? PosterHeight(StreamMedia s) => s.PosterMode is null && Poster is { } p ? s.Width * p.Aspect : null;
        var size = Media switch
        {
            ImageMedia i => new Size2(i.Width, i.Width * (Picture?.Aspect ?? 9 / 16.0)),
            UploadMedia u => new(u.Width, u.Width * (Picture?.Aspect ?? 9 / 16.0)),
            GridMedia g => g.Fullscreen ? room : new(g.Width, g.Height),
            VideoMedia s => new(s.Width, PictureSize is { } known ? s.Width * known.Height / known.Width : s.Height ?? PosterHeight(s) ?? s.Width * 9 / 16),
            StreamMedia s => new(s.Width, PosterHeight(s) ?? s.Height ?? s.Width * 9 / 16),
            _ => room,
        };
        var fit = Math.Min(1, Math.Min(room.Width / Math.Max(1, size.Width), room.Height / Math.Max(1, size.Height)));
        return new(size.Width * fit, size.Height * fit);
    }
}

/// <summary>Waits longer after each failure: 1, 2, 4, then every 8 seconds.</summary>
internal sealed class Backoff
{
    private int attempt;
    public TimeSpan Next() => TimeSpan.FromSeconds(Math.Min(8, 1 << Math.Min(attempt++, 3)));
    public void Reset() => attempt = 0;
}

/// <summary>The picture area: stream, poster until the first frame, live badge, and what went wrong.</summary>
internal sealed partial class MediaView : Grid
{
    private readonly MediaModel model;
    private readonly Image picture = new() { Stretch = Stretch.Uniform };
    private readonly Image poster = new() { OpacityTransition = new() { Duration = TimeSpan.FromMilliseconds(150) } };
    private readonly ProgressRing busy = new() { Width = 20, Height = 20, RequestedTheme = ElementTheme.Dark };
    private readonly Border trouble, badge;

    public MediaView(MediaModel model)
    {
        this.model = model;
        if (model.Media is not StreamMedia { Transparent: true }) Background = Brush(255, 0, 0, 0);
        trouble = new()
        {
            Background = Brush(0x99, 0, 0, 0), CornerRadius = new(14), Padding = new(10, 5, 10, 5), RequestedTheme = ElementTheme.Dark,
            HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center,
            Child = new StackPanel
            {
                Orientation = Orientation.Horizontal, Spacing = 6,
                Children = { new FontIcon { Glyph = "\uE783", FontSize = 14 }, new TextBlock { Text = "No picture", FontSize = 13 } },
            },
        };
        badge = new() { Child = new TextBlock { Text = "Live", FontWeight = Microsoft.UI.Text.FontWeights.Bold, Foreground = Brush(255, 255, 255, 255) } };
        Children.Add(picture);
        if (model.Engine is { } engine)
        {
            // pages get the clicks meant for them; everything else is only looked at
            engine.View.IsHitTestVisible = model.Media is WebMedia;
            Children.Add(engine.View);
        }
        foreach (var part in new UIElement[] { poster, busy, trouble, badge }) Children.Add(part);
    }

    public void Update(PopupProps props, double scale, Size2 size, CornerRadius corners)
    {
        (Width, Height) = (size.Width, size.Height);
        CornerRadius = corners;
        model.Engine?.Round(corners);
        picture.Source = model.Picture?.Source;
        poster.Source = model.Poster?.Source;
        poster.Stretch = (model.Media as StreamMedia)?.PosterMode switch
        {
            "fit" => Stretch.Uniform, "fill" => Stretch.UniformToFill, "center" => Stretch.None, _ => Stretch.Fill,
        };
        poster.Opacity = model.IsPlaying ? 0 : 1;

        var waiting = !model.IsPlaying && model.Picture is null;
        trouble.Visibility = Shown(waiting && model.Problem is not null);
        ToolTipService.SetToolTip(trouble, model.Problem);
        busy.IsActive = waiting && model.Problem is null && model.Poster is null && model.Engine is not null;
        busy.Visibility = Shown(busy.IsActive);

        badge.Visibility = Shown(props.LiveBadge && model.IsPlaying);
        badge.Background = new SolidColorBrush(Colors.Parse(props.LiveBadgeColor) ?? global::Windows.UI.Color.FromArgb(255, 0xFF, 0xA5, 0));
        ((TextBlock)badge.Child).FontSize = Math.Max(10, 14 * scale);
        badge.CornerRadius = new(14 * scale);
        badge.Padding = new(9 * scale, 3 * scale, 9 * scale, 3 * scale);
        badge.Margin = new(12 * scale);
        var place = props.LiveBadgePosition ?? "";
        badge.HorizontalAlignment = place.EndsWith("left") ? HorizontalAlignment.Left : HorizontalAlignment.Right;
        badge.VerticalAlignment = place.StartsWith("top") ? VerticalAlignment.Top : VerticalAlignment.Bottom;
    }

    private static Visibility Shown(bool on) => on ? Visibility.Visible : Visibility.Collapsed;
    private static SolidColorBrush Brush(byte a, byte r, byte g, byte b) => new(global::Windows.UI.Color.FromArgb(a, r, g, b));
}

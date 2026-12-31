using System.Collections.ObjectModel;
using System.Globalization;
using System.Text.Json;

namespace PiPupDesktop;

/// <summary>What is wrong with a request, in words Home Assistant can show.</summary>
public sealed class ProtocolException(string message) : Exception(message);

/// <summary>The order is part of the protocol: the integration sends the index.</summary>
public enum Position { TopRight, TopLeft, BottomRight, BottomLeft, Center, TopCenter, BottomCenter, CenterLeft, CenterRight }

public enum StackAxis { Vertical, Horizontal }

/// <summary>A list that is equal to another with equal items, so records holding one compare by content.</summary>
public sealed class Items<T>(IEnumerable<T> items) : ReadOnlyCollection<T>(items.ToArray()), IEquatable<Items<T>>
{
    public bool Equals(Items<T>? other) => other is not null && this.SequenceEqual(other);
    public override bool Equals(object? obj) => Equals(obj as Items<T>);
    public override int GetHashCode() => this.Aggregate(Count, HashCode.Combine);
}

public sealed record ClockReport(int Seconds, bool Running, int MaxAhead);

public sealed record PopupButton(string Id, string Label, bool? KeepOpen = null);

/// <summary>What fills the picture area.</summary>
public abstract record Media
{
    /// <summary>The protocol's name for it.</summary>
    public abstract string TypeName { get; }
    /// <summary>Null when the media has no sound.</summary>
    public virtual bool? Muted => null;
}

public abstract record StreamMedia(string Uri, double Width, double? Height, bool StartsMuted) : Media
{
    public string? Poster { get; init; }
    public string? PosterMode { get; init; }
    public bool Transparent { get; init; }
    public int? BufferMs { get; init; }
    public override bool? Muted => StartsMuted;
}

public sealed record VideoMedia(string Uri, double Width, double? Height, bool StartsMuted) : StreamMedia(Uri, Width, Height, StartsMuted)
{
    public override string TypeName => "video";
}

public sealed record WebMedia(string Uri, double Width, double? Height, bool StartsMuted) : StreamMedia(Uri, Width, Height, StartsMuted)
{
    public override string TypeName => "web";
}

public sealed record WhepMedia(string Uri, double Width, double? Height, bool StartsMuted) : StreamMedia(Uri, Width, Height, StartsMuted)
{
    public override string TypeName => "whep";
}

public sealed record Tile(string Uri, string? Label, string? Poster);

public sealed record GridMedia(Items<Tile> Tiles, int? AskedColumns, double Width, double Height, double Gap, bool StartsMuted,
                               bool Labels, bool Fullscreen) : Media
{
    public override string TypeName => "grid";
    public override bool? Muted => StartsMuted;

    /// <summary>The number asked for, or the squarest layout: 1, 2, 2, 2, then 3.</summary>
    public int Columns => Tiles.Count <= 1 ? 1 : AskedColumns is { } n ? Math.Clamp(n, 1, Tiles.Count) : Tiles.Count <= 4 ? 2 : 3;
}

public sealed record ImageMedia(string Uri, double Width) : Media
{
    public override string TypeName => "image";
}

public sealed record UploadMedia(byte[] Data, double Width) : Media
{
    public override string TypeName => "bitmap";
    public bool Equals(UploadMedia? other) => other is not null && Width == other.Width && Data.AsSpan().SequenceEqual(other.Data);
    public override int GetHashCode() => HashCode.Combine(Data.Length, Width);
}

/// <summary>
/// One popup as Home Assistant sends it to <c>/notify</c>.
///
/// Unknown fields are ignored so a newer integration keeps working. Sizes are in the sender's pixels,
/// laid out for a 1080p TV; the UI scales them to the screen.
/// </summary>
public sealed record PopupProps
{
    public int Duration { get; init; } = 30;
    public string? Id { get; init; }
    public Position Position { get; init; } = Position.TopRight;
    public string? Title { get; init; }
    public string? Message { get; init; }
    /// <summary>Null means "not sent": the app's own look applies.</summary>
    public string? BackgroundColor { get; init; }
    public string? TitleColor { get; init; }
    public string? MessageColor { get; init; }
    public double TitleSize { get; init; } = 16;
    public double MessageSize { get; init; } = 12;
    public Media? Media { get; init; }
    public string? Icon { get; init; }
    public bool IconOnRight { get; init; }
    public double IconWidth { get; init; } = 96;
    public string? Tts { get; init; }
    public string? TtsLanguage { get; init; }
    public string? Urgency { get; init; }
    public string? BorderColor { get; init; }
    public double? BorderWidth { get; init; }
    public double? CornerRadius { get; init; }
    public bool ShowProgress { get; init; }
    public ClockReport? Clock { get; init; }
    public Items<PopupButton> Buttons { get; init; } = new([]);
    public string? Callback { get; init; }
    public bool DismissScreensaver { get; init; } = true;
    public string? Sound { get; init; }
    public double? SoundVolume { get; init; }
    public double? ButtonSize { get; init; }
    public string? ButtonColor { get; init; }
    public string? ButtonFocusColor { get; init; }
    public string? ButtonTextColor { get; init; }
    public string? ButtonBorderColor { get; init; }
    public double? ButtonCornerRadius { get; init; }
    public double? Padding { get; init; }
    public string? Animation { get; init; }
    public double? Opacity { get; init; }
    public bool BringToFront { get; init; }
    public bool LiveBadge { get; init; }
    public string? LiveBadgeColor { get; init; }
    public string? LiveBadgePosition { get; init; }
    public bool MediaFullBleed { get; init; }
    public bool ButtonsInline { get; init; }
    public string? Stack { get; init; }
    public bool Fullscreen { get; init; }
    public double? Width { get; init; }
    public bool ButtonsKeepOpen { get; init; }
    /// <summary>False lets clicks through to the app behind (integration 2.3.0). Ignored with buttons.</summary>
    public bool Touch { get; init; } = true;

    public bool Indefinite => Duration <= 0;
    public bool CoversScreen => Fullscreen || Media is GridMedia { Fullscreen: true };

    /// <summary>Null for a popup that keeps its fixed position. The centre never stacks.</summary>
    public StackAxis? StackAxis => Position == Position.Center || CoversScreen ? null : Stack?.ToLowerInvariant() switch
    {
        "vertical" => PiPupDesktop.StackAxis.Vertical,
        "horizontal" => PiPupDesktop.StackAxis.Horizontal,
        _ => null,
    };

    /// <summary>
    /// Same popup apart from things that do not change what is drawn, so the view (and its stream) can
    /// stay. The callback is ignored because it carries a fresh token on every send.
    /// </summary>
    public bool SameContent(PopupProps other) => ContentOnly == other.ContentOnly;

    private PopupProps ContentOnly => this with
    {
        Duration = 0, Tts = null, TtsLanguage = null, Sound = null, SoundVolume = null, BringToFront = false, Callback = null, Clock = null,
    };

    public static PopupProps Parse(ReadOnlyMemory<byte> json)
    {
        Fields fields;
        try
        {
            using var document = JsonDocument.Parse(json);
            fields = Fields.Of(document.RootElement.Clone()) ?? throw new ProtocolException("body is not a JSON object");
        }
        catch (JsonException) { throw new ProtocolException("body is not a JSON object"); }
        return Parse(fields);
    }

    /// <summary>A multipart upload: every value is text, and the picture is a file part.</summary>
    public static PopupProps Parse(IReadOnlyDictionary<string, string> form, byte[]? image)
    {
        // structured values cannot travel as text; the integration drops or stringifies them
        var fields = new Fields(form.Where(p => p.Key is not ("media" or "buttons" or "clock" or "callback"))
            .ToDictionary(p => p.Key, p => JsonSerializer.SerializeToElement(p.Value)));
        var popup = Parse(fields);
        return image is null ? popup : popup with { Media = new UploadMedia(image, fields.Double("imageWidth") ?? 480) };
    }

    private static PopupProps Parse(Fields f) => new()
    {
        Duration = f.Int("duration") ?? 30,
        Id = f.Text("id"),
        Position = f.Position() ?? Position.TopRight,
        Title = f.Text("title"),
        Message = f.Text("message"),
        BackgroundColor = f.Text("backgroundColor"),
        TitleColor = f.Text("titleColor"),
        MessageColor = f.Text("messageColor"),
        TitleSize = f.Double("titleSize") ?? 16,
        MessageSize = f.Double("messageSize") ?? 12,
        Icon = f.Text("icon"),
        IconOnRight = f.Text("iconPosition")?.ToLowerInvariant() == "right",
        IconWidth = f.Double("iconWidth") ?? 96,
        Tts = f.Text("tts"),
        TtsLanguage = f.Text("ttsLanguage"),
        Urgency = f.Text("urgency"),
        BorderColor = f.Text("borderColor"),
        BorderWidth = f.Double("borderWidth"),
        CornerRadius = f.Double("cornerRadius"),
        ShowProgress = f.Bool("showProgress") ?? false,
        Clock = f.Object("clock") is { } c
            ? new(c.Int("seconds") ?? 0, c.Bool("running") ?? false, Math.Clamp(c.Int("maxAhead") ?? 6, 0, 60)) : null,
        Buttons = new(f.Objects("buttons").Select(b => new PopupButton(
            b.Text("id") ?? throw NoLabel, b.Text("label") ?? throw NoLabel, b.Bool("keepOpen")))),
        Callback = f.Text("callback"),
        DismissScreensaver = f.Bool("dismissScreensaver") ?? true,
        Sound = f.Text("sound"),
        SoundVolume = f.Double("soundVolume"),
        ButtonSize = f.Double("buttonSize"),
        ButtonColor = f.Text("buttonColor"),
        ButtonFocusColor = f.Text("buttonFocusColor"),
        ButtonTextColor = f.Text("buttonTextColor"),
        ButtonBorderColor = f.Text("buttonBorderColor"),
        ButtonCornerRadius = f.Double("buttonCornerRadius"),
        Padding = f.Double("padding"),
        Animation = f.Text("animation"),
        Opacity = f.Double("opacity"),
        BringToFront = f.Bool("bringToFront") ?? false,
        LiveBadge = f.Bool("liveBadge") ?? false,
        LiveBadgeColor = f.Text("liveBadgeColor"),
        LiveBadgePosition = f.Text("liveBadgePosition"),
        MediaFullBleed = f.Bool("mediaFullBleed") ?? false,
        ButtonsInline = f.Bool("buttonsInline") ?? false,
        Stack = f.Text("stack"),
        Fullscreen = f.Bool("fullscreen") ?? false,
        Width = f.Double("width"),
        ButtonsKeepOpen = f.Bool("buttonsKeepOpen") ?? false,
        Touch = f.Bool("touch") ?? true,
        Media = f.Object("media") is { } m ? ParseMedia(m) : null,
    };

    private static ProtocolException NoLabel => new("a button needs an id and a label");

    private static Media? ParseMedia(Fields f)
    {
        static string Uri(Fields s) => s.Text("uri") ?? throw new ProtocolException("media needs a uri");
        static T Stream<T>(Fields s, T made) where T : StreamMedia => made with
        {
            Poster = s.Text("poster"), PosterMode = s.Text("posterMode"), Transparent = s.Bool("transparent") ?? false, BufferMs = s.Int("bufferMs"),
        };
        if (f.Object("video") is { } v)
            return Stream(v, new VideoMedia(Uri(v), v.Double("width") ?? 480, v.Double("height"), v.Bool("muted") ?? false));
        if (f.Object("web") is { } w)
            return Stream(w, new WebMedia(Uri(w), w.Double("width") ?? 640, w.Double("height") ?? 480, w.Bool("muted") ?? false));
        if (f.Object("whep") is { } h)
            return Stream(h, new WhepMedia(Uri(h), h.Double("width") ?? 640, h.Double("height") ?? 360, h.Bool("muted") ?? true));
        if (f.Object("image") is { } i) return new ImageMedia(Uri(i), i.Double("width") ?? 480);
        if (f.Object("grid") is { } g)
        {
            var tiles = g.Objects("items").Select(t => new Tile(t.Text("uri") ?? "", t.Text("label"), t.Text("poster"))).ToList();
            return new GridMedia(new(tiles.Where(t => t.Uri != "").Take(9)), g.Int("columns"), g.Double("width") ?? 1280, g.Double("height") ?? 720,
                                 g.Double("gap") ?? 4, g.Bool("muted") ?? true, g.Bool("labels") ?? true, g.Bool("fullscreen") ?? false);
        }
        return f.IsEmpty ? null : throw new ProtocolException("unknown media type: " + string.Join(", ", f.Keys.Order()));
    }
}

/// <summary>Typed access to a JSON object. Numbers and booleans may arrive as text.</summary>
internal sealed class Fields(Dictionary<string, JsonElement> values)
{
    public static Fields? Of(JsonElement e)
    {
        if (e.ValueKind != JsonValueKind.Object) return null;
        var values = new Dictionary<string, JsonElement>();
        foreach (var p in e.EnumerateObject()) values[p.Name] = p.Value;
        return new(values);
    }

    public bool IsEmpty => values.Count == 0;
    public IEnumerable<string> Keys => values.Keys;

    private JsonElement? Value(string key) => values.TryGetValue(key, out var v) && v.ValueKind != JsonValueKind.Null ? v : null;

    public string? Text(string key) => Value(key) switch
    {
        null => null,
        { ValueKind: JsonValueKind.String } v => v.GetString(),
        { ValueKind: JsonValueKind.Number } v => v.TryGetInt64(out var n) ? n.ToString(CultureInfo.InvariantCulture)
            : v.GetDouble().ToString("R", CultureInfo.InvariantCulture),
        { ValueKind: JsonValueKind.True } => "true",
        { ValueKind: JsonValueKind.False } => "false",
        _ => throw new ProtocolException($"{key} must be text"),
    };

    public double? Double(string key)
    {
        if (Value(key) is not { } v) return null;
        double n = double.NaN;
        if (v.ValueKind == JsonValueKind.Number) n = v.GetDouble();
        else if (v.ValueKind == JsonValueKind.String
                 && !double.TryParse(v.GetString(), NumberStyles.Float, CultureInfo.InvariantCulture, out n)) n = double.NaN;
        return double.IsFinite(n) ? n : throw new ProtocolException($"{key} must be a number");
    }

    public int? Int(string key)
    {
        if (Double(key) is not { } n) return null;
        return Math.Abs(n) < int.MaxValue ? (int)n : throw new ProtocolException($"{key} is out of range");
    }

    public bool? Bool(string key) => Value(key) switch
    {
        null => null,
        { ValueKind: JsonValueKind.True } => true,
        { ValueKind: JsonValueKind.False } => false,
        { ValueKind: JsonValueKind.String } v when Switch(v.GetString()) is { } on => on,
        _ => throw new ProtocolException($"{key} must be true or false"),
    };

    internal static bool? Switch(string? text) => text?.ToLowerInvariant() switch
    {
        "true" or "1" or "on" => true,
        "false" or "0" or "off" => false,
        _ => null,
    };

    public Fields? Object(string key) => Value(key) is not { } v ? null : Of(v) ?? throw new ProtocolException($"{key} must be an object");

    public IEnumerable<Fields> Objects(string key) => Value(key) switch
    {
        null => [],
        { ValueKind: JsonValueKind.Array } v => v.EnumerateArray().Select(e => Of(e) ?? throw new ProtocolException($"{key} must hold objects")),
        _ => throw new ProtocolException($"{key} must be a list"),
    };

    public Position? Position()
    {
        if (Value("position") is { ValueKind: JsonValueKind.String } v && Enum.GetNames<Position>().Contains(v.GetString()))
            return Enum.Parse<Position>(v.GetString()!);
        if (Int("position") is not { } index) return null;
        return Enum.IsDefined((Position)index) ? (Position)index : throw new ProtocolException($"unknown position {index}");
    }
}

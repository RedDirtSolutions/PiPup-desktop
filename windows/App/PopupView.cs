using System.Globalization;
using Microsoft.UI.Text;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Documents;
using Microsoft.UI.Xaml.Media;
using Color = global::Windows.UI.Color;

namespace PiPupDesktop;

/// <summary>The content of one popup. Dimensions arrive in 1080p pixels and are multiplied by the scale.</summary>
internal sealed partial class PopupView : Grid
{
    private readonly SystemBackdropElement acrylic;
    private readonly Border background = new();
    private readonly FittedWidth fitted = new();
    private readonly Border mediaPlace = new() { HorizontalAlignment = HorizontalAlignment.Center };
    private readonly Border contentPlace = new();
    private readonly Border outline = new() { IsHitTestVisible = false };
    private readonly StackPanel controls;
    private readonly Button mute, close;

    private PopupProps props = new();
    private double scale = 1, pixels = 1;
    private Look look;
    private Size2 room;
    private PopupStyle style;
    private MediaView? mediaView;

    public ClockModel Clock { get; } = new();

    public event Action? CloseAsked;
    public event Action<PopupButton>? ButtonPressed;

    /// <param name="acrylic">Lies behind this view.</param>
    public PopupView(SystemBackdropElement acrylic)
    {
        this.acrylic = acrylic;
        style = new(props, look);
        fitted.Children.Add(new StackPanel { Children = { mediaPlace, contentPlace } });
        mute = Control("\uE74F", "Unmute", () => Media?.ToggleMute());
        close = Control("\uE711", "Close", () => CloseAsked?.Invoke());
        controls = new()
        {
            Orientation = Orientation.Horizontal, Spacing = 6, Margin = new(6), Visibility = Visibility.Collapsed,
            HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Top, Children = { mute, close },
        };
        foreach (var child in new UIElement[] { background, fitted, outline, controls }) Children.Add(child);
    }

    public MediaModel? Media
    {
        get;
        set
        {
            if (field is not null) field.Changed -= MediaChanged;
            field = value;
            mediaView = value is null ? null : new(value);
            mediaPlace.Child = mediaView;
            if (value is not null) value.Changed += MediaChanged;
        }
    }

    /// <summary>The close and mute buttons are there while the pointer is.</summary>
    public bool IsHovered
    {
        get;
        set
        {
            field = value;
            controls.Visibility = value ? Visibility.Visible : Visibility.Collapsed;
        }
    }

    public void Stop()
    {
        Media?.Stop();
        Clock.Stop();
    }

    /// <param name="pixels">Pixels per unit on the popup's display.</param>
    /// <param name="room">The most space there is on the screen.</param>
    public void Draw(PopupProps props, double scale, double pixels, Look look, Countdown? countdown, Size2 room)
    {
        (this.props, this.scale, this.pixels, this.look, this.room) = (props, scale, pixels, look, room);
        style = new(props, look);
        RequestedTheme = style.Background is null ? ElementTheme.Default : ElementTheme.Dark;
        var radius = new CornerRadius(style.CornerRadius * scale);
        acrylic.Visibility = style.Background is null ? Visibility.Visible : Visibility.Collapsed;
        acrylic.CornerRadius = background.CornerRadius = radius;
        background.Background = style.Background is { } color ? new SolidColorBrush(color) : null;

        outline.CornerRadius = radius;
        if (style.BorderWidth > 0)
        {
            outline.BorderThickness = new(Math.Max(1, style.BorderWidth * scale));
            outline.BorderBrush = new SolidColorBrush(style.BorderColor);
        }
        else
        {
            // the hairline Windows draws around its own flyouts
            outline.BorderThickness = new(style.Background is null ? 1 : 0);
            outline.BorderBrush = (Brush)Application.Current.Resources["SurfaceStrokeColorFlyoutBrush"];
        }

        Clock.Clear();
        var hasContent = !FullBleed || HasHeader || props.Buttons.Count > 0 || countdown is not null;
        contentPlace.Child = hasContent && Content(countdown) is { Children.Count: > 0 } content ? content : null;
        MediaChanged();
    }

    /// <summary>The parts that depend on what the stream or picture turned out to be.</summary>
    private void MediaChanged()
    {
        var hasContent = contentPlace.Child is not null;
        contentPlace.Padding = hasContent ? new(Pad, FullBleed ? Pad * 2 / 3 : Pad, Pad, FullBleed ? Pad * 2 / 3 : Pad) : default;
        mediaPlace.Margin = default;
        if (Media is { } media && mediaView is not null)
        {
            var size = MediaSize(media);
            var radius = Math.Max(0, style.CornerRadius * scale - (FullBleed ? 0 : Pad));
            if (props.CoversScreen) radius = 0;
            mediaView.Update(props, scale, size, FullBleed && hasContent ? new(radius, radius, 0, 0) : new(radius));
            if (!FullBleed)
            {
                mediaPlace.Margin = new(Pad, Pad, Pad, hasContent ? 0 : Pad);
                if (hasContent) contentPlace.Padding = new(Pad, 10 * scale, Pad, Pad);
            }
        }
        fitted.Range = WidthRange;
        mute.Visibility = Media is { HasSound: true } ? Visibility.Visible : Visibility.Collapsed;
        var muted = Media?.IsMuted == true;
        ((FontIcon)mute.Content).Glyph = muted ? "\uE74F" : "\uE767";
        AutomationProperties.SetName(mute, muted ? "Unmute" : "Mute");
    }

    private double Pad => Math.Max(0, props.Padding ?? 20) * scale;
    private bool FullBleed => props.MediaFullBleed && Media is not null;
    private bool HasText => !string.IsNullOrEmpty(props.Title) || !string.IsNullOrEmpty(props.Message);
    private bool HasIcon => !string.IsNullOrEmpty(props.Icon);
    private bool HasHeader => HasText || HasIcon || (props.ButtonsInline && props.Buttons.Count > 0);

    /// <summary>Small enough to leave room for the padding and the text.</summary>
    private Size2 MediaSize(MediaModel media)
    {
        double inset = FullBleed ? 0 : 2 * Pad, text = HasHeader || props.Buttons.Count > 0 ? 60 * scale : 0;
        var box = media.BoxFor(new(Math.Max(1, room.Width - inset) / scale, Math.Max(1, room.Height - inset - text) / scale));
        return new(Whole(box.Width * scale), Whole(box.Height * scale));
    }

    /// <summary>A whole number of pixels, so that a picture is not blurred.</summary>
    private double Whole(double units) => Math.Round(units * pixels, MidpointRounding.AwayFromZero) / pixels;

    /// <summary>
    /// A width from the sender is exact. Otherwise text-only popups wrap at a comfortable line length, and text
    /// beside media wraps to the media's width.
    /// </summary>
    private (double Least, double Most) WidthRange
    {
        get
        {
            if (props.Width is > 0 and var width)
            {
                var exact = Math.Min(Math.Clamp(width, 120, 3840) * scale, room.Width);
                return (exact, exact);
            }
            var wanted = Media is { } media ? MediaSize(media).Width + (FullBleed ? 0 : 2 * Pad) : 640 * scale;
            var most = Math.Min(Math.Max(wanted, 240 * scale), room.Width);
            return (Math.Min(240 * scale, most), most);
        }
    }

    // The content below the picture

    private StackPanel Content(Countdown? countdown)
    {
        var column = new StackPanel { Spacing = 10 * scale };
        if (HasHeader) column.Children.Add(Header());
        if (!props.ButtonsInline && props.Buttons.Count > 0)
        {
            var rows = new StackPanel { Spacing = 8 * scale };
            foreach (var row in ButtonRows()) rows.Children.Add(ButtonRow(row));
            column.Children.Add(rows);
        }
        if (countdown is not null) column.Children.Add(countdown.Bar(style.TitleColor ?? (style.IsDark ? White : Black), Math.Max(3, 5 * scale)));
        return column;
    }

    private Grid Header()
    {
        var header = new Grid { ColumnSpacing = 12 * scale };
        void Add(FrameworkElement part, bool fills = false)
        {
            header.ColumnDefinitions.Add(new() { Width = fills ? new(1, GridUnitType.Star) : GridLength.Auto });
            part.VerticalAlignment = VerticalAlignment.Center;
            SetColumn(part, header.Children.Count);
            header.Children.Add(part);
        }
        if (HasIcon && !props.IconOnRight) Add(Icon());
        Add(Texts(), true);
        if (HasIcon && props.IconOnRight) Add(Icon());
        if (props.ButtonsInline && props.Buttons.Count > 0) Add(ButtonRow(props.Buttons));
        return header;
    }

    private StackPanel Texts()
    {
        var texts = new StackPanel { Spacing = 2 };
        void Add(string? text, double size, Color? color, bool isTitle)
        {
            if (string.IsNullOrEmpty(text)) return;
            var block = new TextBlock
            {
                TextWrapping = TextWrapping.Wrap, FontSize = TextSize(size), FontWeight = isTitle ? FontWeights.SemiBold : FontWeights.Normal,
                Opacity = color is null && !isTitle ? 0.85 : 1,
            };
            if (color is { } c) block.Foreground = new SolidColorBrush(c);
            Clock.Fill(block, text);
            texts.Children.Add(block);
        }
        Add(props.Title, props.TitleSize, style.TitleColor, true);
        Add(props.Message, props.MessageSize, style.MessageColor, false);
        return texts;
    }

    /// <summary>Text shrinks with the layout but stays readable at desk distance.</summary>
    private double TextSize(double size) => Math.Max(11, size * scale);

    private Image Icon()
    {
        var size = Math.Max(1, props.IconWidth * scale);
        var image = new Image { Width = size, MaxHeight = size };
        AutomationProperties.SetAccessibilityView(image, AccessibilityView.Raw);
        _ = Load();
        return image;

        async Task Load() => image.Source = (await Picture.Fetch(props.Icon!))?.Source;
    }

    /// <summary>At most three to a row, spread evenly: 4 is 2 + 2, 5 is 3 + 2.</summary>
    private IEnumerable<PopupButton[]> ButtonRows()
    {
        int count = props.Buttons.Count, rows = (count + 2) / 3, start = 0;
        for (var row = 0; row < rows; row++)
        {
            var size = count / rows + (row < count % rows ? 1 : 0);
            yield return props.Buttons.Skip(start).Take(size).ToArray();
            start += size;
        }
    }

    private StackPanel ButtonRow(IEnumerable<PopupButton> buttons)
    {
        var row = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 * scale };
        foreach (var each in buttons)
        {
            var button = new Button { Content = each.Label, IsTabStop = false, AllowFocusOnInteraction = false };
            button.Click += (_, _) => ButtonPressed?.Invoke(each);
            Dress(button);
            row.Children.Add(button);
        }
        return row;
    }

    /// <summary>System buttons, unless the sender styles them or the classic look is chosen.</summary>
    private void Dress(Button button)
    {
        var size = props.ButtonSize ?? 14;
        button.FontSize = TextSize(size);
        var styled = props.ButtonColor ?? props.ButtonFocusColor ?? props.ButtonTextColor ?? props.ButtonBorderColor;
        if (styled is null && props.ButtonCornerRadius is null && look == Look.Native) return;
        // the TV app's button, with its focus colour shown under the pointer
        button.CornerRadius = new(Math.Max(0, props.ButtonCornerRadius ?? 12) * scale);
        double x = Math.Max(8, size / 14 * 24 * scale), y = Math.Max(4, size / 14 * 10 * scale);
        button.Padding = new(x, y, x, y);
        var border = Colors.Parse(props.ButtonBorderColor);
        Paint(button, Colors.Parse(props.ButtonColor) ?? Color.FromArgb(0x33, 255, 255, 255),
              Colors.Parse(props.ButtonFocusColor) ?? Color.FromArgb(255, 0x29, 0x79, 0xFF), Colors.Parse(props.ButtonTextColor) ?? White,
              border ?? Color.FromArgb(0x66, 255, 255, 255), border ?? White);
    }

    private static void Paint(Button button, Color fill, Color active, Color text, Color border, Color activeBorder)
    {
        foreach (var state in new[] { "", "PointerOver", "Pressed" })
        {
            button.Resources["ButtonBackground" + state] = new SolidColorBrush(state == "" ? fill : active);
            button.Resources["ButtonForeground" + state] = new SolidColorBrush(text);
            button.Resources["ButtonBorderBrush" + state] = new SolidColorBrush(state == "" ? border : activeBorder);
        }
    }

    private static readonly Color White = Color.FromArgb(255, 255, 255, 255), Black = Color.FromArgb(255, 0, 0, 0);

    /// <summary>A round button that is legible on any picture.</summary>
    private static Button Control(string glyph, string name, Action action)
    {
        var button = new Button
        {
            Content = new FontIcon { Glyph = glyph, FontSize = 9 }, Width = 20, Height = 20, Padding = new(0), CornerRadius = new(10), IsTabStop = false,
            AllowFocusOnInteraction = false,
        };
        Paint(button, Color.FromArgb(0xD0, 0x20, 0x20, 0x20), Color.FromArgb(255, 0x45, 0x45, 0x45), White, Color.FromArgb(0x50, 255, 255, 255), White);
        AutomationProperties.SetName(button, name);
        button.Click += (_, _) => action();
        return button;
    }
}

/// <summary>As wide as the content wants to be, within a range; content that wants more wraps.</summary>
internal sealed partial class FittedWidth : Panel
{
    public (double Least, double Most) Range
    {
        get;
        set
        {
            field = value;
            InvalidateMeasure();
        }
    }

    protected override global::Windows.Foundation.Size MeasureOverride(global::Windows.Foundation.Size available)
    {
        var child = Children[0];
        child.Measure(new(double.PositiveInfinity, double.PositiveInfinity));
        var width = Math.Min(Math.Max(Math.Ceiling(child.DesiredSize.Width), Range.Least), Range.Most);
        child.Measure(new(width, double.PositiveInfinity));
        return new(width, child.DesiredSize.Height);
    }

    protected override global::Windows.Foundation.Size ArrangeOverride(global::Windows.Foundation.Size final)
    {
        Children[0].Arrange(new(0, 0, final.Width, final.Height));
        return final;
    }
}

/// <summary>What the sender asked for, with the chosen look filling the gaps. Null follows Windows' light or dark mode.</summary>
internal sealed class PopupStyle
{
    public Color? Background { get; }
    public Color? TitleColor { get; }
    public Color? MessageColor { get; }
    public Color BorderColor { get; }
    public double BorderWidth { get; }
    public double CornerRadius { get; }
    public bool IsDark { get; }

    public PopupStyle(PopupProps props, Look look)
    {
        (double Width, string Color)? preset = props.Urgency?.ToLowerInvariant() switch
        {
            "info" => (4, "#2196F3"), "warning" => (6, "#FF9800"), "critical" => (8, "#F44336"), _ => null,
        };
        var white = Color.FromArgb(255, 255, 255, 255);
        var classic = look == Look.Classic;
        BorderWidth = Math.Max(0, props.BorderWidth ?? preset?.Width ?? (props.BorderColor is null ? 0 : 4));
        BorderColor = Colors.Parse(props.BorderColor) ?? Colors.Parse(preset?.Color) ?? white;
        Background = Colors.Parse(props.BackgroundColor) ?? (classic ? Color.FromArgb(0xCC, 0, 0, 0) : null);
        CornerRadius = Math.Max(0, props.CornerRadius ?? (classic ? BorderWidth > 0 ? 8 : 0 : 8));
        // a painted background keeps the white text its sender designed for
        Color? standard = Background is null ? null : white;
        TitleColor = Colors.Parse(props.TitleColor) ?? standard;
        MessageColor = Colors.Parse(props.MessageColor) ?? standard;
        IsDark = Background is not null || Application.Current.RequestedTheme == ApplicationTheme.Dark;
    }
}

internal static class Colors
{
    /// <summary>
    /// <c>#RRGGBB</c> or Android's <c>#AARRGGBB</c>. Null for anything else, so a typo falls back to the default
    /// instead of losing the popup.
    /// </summary>
    public static Color? Parse(string? text)
    {
        if (text is not { Length: 7 or 9 } || text[0] != '#' || !uint.TryParse(text.AsSpan(1), NumberStyles.AllowHexSpecifier, null, out var v)) return null;
        return Color.FromArgb(text.Length == 9 ? (byte)(v >> 24) : (byte)255, (byte)(v >> 16), (byte)(v >> 8), (byte)v);
    }
}

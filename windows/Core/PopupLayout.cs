namespace PiPupDesktop;

public readonly record struct Size2(double Width, double Height);

/// <summary>A rectangle whose y grows upwards, as in the Mac app. Only the window code knows about pixels and y growing down.</summary>
public readonly record struct Box(double X, double Y, double Width, double Height)
{
    public double MaxX => X + Width;
    public double MaxY => Y + Height;
    public double MidX => X + Width / 2;
    public double MidY => Y + Height / 2;
    public Size2 Size => new(Width, Height);
    public Box Rounded => this with { X = Round(X), Y = Round(Y) };
    public Box Inset(double by) => new(X + by, Y + by, Math.Max(0, Width - 2 * by), Math.Max(0, Height - 2 * by));
    public Box Moved(double dx, double dy) => this with { X = X + dx, Y = Y + dy };
    private static double Round(double v) => Math.Round(v, MidpointRounding.AwayFromZero);
}

/// <summary>Where popups go on a screen. Pure arithmetic.</summary>
public static class PopupLayout
{
    /// <summary>Gap to the screen edge and between stacked popups, in the sender's pixels.</summary>
    public const double Margin = 20, Gap = 12;

    /// <summary>Senders lay popups out for a 1080p TV. Shrink that canvas to fit, never enlarge it.</summary>
    public static double Scale(Size2 area) => Math.Min(1, Math.Min(area.Width / 1920, area.Height / 1080));

    public sealed record Item(string Key, Size2 Size, Position Position, StackAxis? Axis);

    /// <summary>
    /// Frames for <paramref name="items"/>, oldest first. Popups without an axis sit at their position and may
    /// overlap; the others line up away from the edge. A stack that reaches the far side of the screen continues
    /// in a new row or column, so nothing ends up out of sight.
    /// </summary>
    public static Dictionary<string, Box> Arrange(IEnumerable<Item> items, Box area, double scale)
    {
        double margin = Margin * scale, gap = Gap * scale;
        var frames = new Dictionary<string, Box>();
        var all = items.ToList();
        foreach (var item in all.Where(i => i.Axis is null)) frames[item.Key] = Place(item.Size, item.Position, area, margin);
        foreach (var stack in all.Where(i => i.Axis is not null).GroupBy(i => (i.Position, i.Axis)))
        {
            var vertical = stack.Key.Axis == StackAxis.Vertical;
            var (dirX, dirY) = Direction(stack.Key.Position);
            double along = 0;      // from the first popup to the start of the next
            double across = 0;     // from the first row or column to the current one
            double thickness = 0;
            Box? first = null;
            foreach (var item in stack)
            {
                var frame = Place(item.Size, item.Position, area, margin);
                var start = first ?? frame;
                Box Moved()
                {
                    var f = frame;
                    if (vertical)
                    {
                        // a centred stack grows from the first popup's top edge
                        if (dirY == 0) f = f with { Y = start.MaxY - f.Height };
                        return f.Moved((dirX == 0 ? 1 : dirX) * across, (dirY == 0 ? -1 : dirY) * along);
                    }
                    if (dirX == 0) f = f with { X = start.X };
                    return f.Moved((dirX == 0 ? 1 : dirX) * along, (dirY == 0 ? -1 : dirY) * across);
                }
                var candidate = Moved();
                var fits = new Box(area.X - 0.5, area.Y - 0.5, area.Width + 1, area.Height + 1);
                var overflows = vertical ? candidate.Y < fits.Y || candidate.MaxY > fits.MaxY : candidate.X < fits.X || candidate.MaxX > fits.MaxX;
                if (overflows && along > 0)
                {
                    across += thickness + gap;
                    along = thickness = 0;
                    candidate = Moved();
                }
                frame = Keep(candidate, area);
                first ??= frame;
                frames[item.Key] = frame.Rounded;
                along += (vertical ? item.Size.Height : item.Size.Width) + gap;
                thickness = Math.Max(thickness, vertical ? item.Size.Width : item.Size.Height);
            }
        }
        return frames;
    }

    private static Box Place(Size2 size, Position position, Box area, double margin)
    {
        var (dx, dy) = Direction(position);
        var x = dx > 0 ? area.X + margin : dx < 0 ? area.MaxX - margin - size.Width : area.MidX - size.Width / 2;
        var y = dy > 0 ? area.Y + margin : dy < 0 ? area.MaxY - margin - size.Height : area.MidY - size.Height / 2;
        return new Box(x, y, size.Width, size.Height).Rounded;
    }

    /// <summary>Moves a frame the least needed to be fully inside; one that is too big keeps its top left corner in view.</summary>
    public static Box Keep(Box frame, Box area) => frame with
    {
        X = Math.Max(area.X, Math.Min(frame.X, area.MaxX - frame.Width)),
        Y = Math.Min(area.MaxY - frame.Height, Math.Max(frame.Y, area.Y)),
    };

    /// <summary>The way to the middle of the screen: 1 right/up, -1 left/down, 0 on a centred axis.</summary>
    private static (double X, double Y) Direction(Position position) => (
        position switch
        {
            Position.TopLeft or Position.BottomLeft or Position.CenterLeft => 1,
            Position.TopRight or Position.BottomRight or Position.CenterRight => -1,
            _ => 0,
        },
        position switch
        {
            Position.BottomLeft or Position.BottomRight or Position.BottomCenter => 1,
            Position.TopLeft or Position.TopRight or Position.TopCenter => -1,
            _ => 0,
        });
}

/// <summary>
/// Where someone dragged a popup: a distance from the nearest corner, so it stays put when the popup changes
/// size and still makes sense when the screen does.
/// </summary>
/// <param name="Screen">The display it was dropped on.</param>
public sealed record Placement(bool FromRight, bool FromTop, double Dx, double Dy, string Screen)
{
    public static Placement Of(Box frame, Box area, string screen)
    {
        bool right = frame.MidX > area.MidX, top = frame.MidY > area.MidY;
        return new(right, top, right ? area.MaxX - frame.MaxX : frame.X - area.X, top ? area.MaxY - frame.MaxY : frame.Y - area.Y, screen);
    }

    public Box Frame(Size2 size, Box area)
    {
        var x = FromRight ? area.MaxX - Dx - size.Width : area.X + Dx;
        var y = FromTop ? area.MaxY - Dy - size.Height : area.Y + Dy;
        return PopupLayout.Keep(new(x, y, size.Width, size.Height), area).Rounded;
    }
}

using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Documents;
using Microsoft.UI.Xaml.Hosting;
using Microsoft.UI.Xaml.Media;

namespace PiPupDesktop;

/// <summary>Counts the <c>{clock}</c> of one popup, waking only when the shown second changes.</summary>
internal sealed class ClockModel
{
    private readonly List<(TextBlock Block, string Text)> blocks = [];
    private PopupClock? clock;
    private CancellationTokenSource? ticking;

    public string? Text { get; private set; }

    public void Update(ClockReport? report)
    {
        Stop();
        var now = Environment.TickCount64;
        if (report is null) clock = null;
        else if (clock is null) clock = new(report, now);
        else clock.Update(report, now);
        Show();
        if (clock is not null) _ = Tick((ticking = new()).Token);
    }

    private async Task Tick(CancellationToken stop)
    {
        while (clock?.NextTick(Environment.TickCount64) is { } next)
        {
            try { await Task.Delay((int)Math.Max(1, next - Environment.TickCount64), stop); }
            catch (OperationCanceledException) { return; }
            Show();
        }
    }

    private void Show()
    {
        Text = clock?.Text(Environment.TickCount64);
        foreach (var (block, text) in blocks) block.Text = Filled(text);
    }

    public void Stop() => ticking?.Cancel();

    public void Clear() => blocks.Clear();

    /// <summary>Puts the text in the block, and keeps the time in it up to date.</summary>
    public void Fill(TextBlock block, string text)
    {
        block.Text = Filled(text);
        if (!text.Contains(PopupClock.Placeholder)) return;
        // keeps a counting clock from shifting the text beside it
        Typography.SetNumeralAlignment(block, FontNumeralAlignment.Tabular);
        blocks.Add((block, text));
    }

    private string Filled(string text) => Text is null ? text : text.Replace(PopupClock.Placeholder, Text);
}

/// <summary>The time a popup has left, as a shrinking bar.</summary>
/// <param name="Start">On <see cref="Environment.TickCount64"/>'s clock.</param>
internal sealed record Countdown(long Start, double Seconds)
{
    public static Countdown? For(PopupProps props) =>
        props.ShowProgress && !props.Indefinite ? new(Environment.TickCount64, props.Duration) : null;

    /// <summary>Animated by Windows' compositor, so a visible countdown costs this app nothing.</summary>
    public FrameworkElement Bar(global::Windows.UI.Color color, double height)
    {
        var fill = new Border { Background = new SolidColorBrush(color) };
        var faint = color;
        faint.A = (byte)(color.A / 5);
        var bar = new Grid { Height = height, CornerRadius = new(height / 2), Background = new SolidColorBrush(faint), Children = { fill } };
        AutomationProperties.SetAccessibilityView(bar, AccessibilityView.Raw);
        var left = Math.Clamp(1 - (Environment.TickCount64 - Start) / 1000.0 / Seconds, 0, 1);
        var visual = ElementCompositionPreview.GetElementVisual(fill);
        var shrink = visual.Compositor.CreateScalarKeyFrameAnimation();
        shrink.InsertKeyFrame(0, (float)left);
        shrink.InsertKeyFrame(1, 0, visual.Compositor.CreateLinearEasingFunction());
        shrink.Duration = TimeSpan.FromSeconds(Math.Clamp(left * Seconds, 0.01, 86_400));
        visual.StartAnimation("Scale.X", shrink);
        return bar;
    }
}

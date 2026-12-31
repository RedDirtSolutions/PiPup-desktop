namespace PiPupDesktop;

/// <summary>
/// The time behind <c>{clock}</c> in a title or message, e.g. a song's position.
///
/// The sender reports it every few seconds and the PC counts in between, but never more than
/// <c>MaxAhead</c> past the last report, so a player that vanished does not count on.
/// Times are in milliseconds on any steady clock.
/// </summary>
public sealed class PopupClock
{
    public const string Placeholder = "{clock}";

    private int start, limit;
    private long since;
    private bool running;

    public PopupClock(ClockReport report, long now) => Restart(report, now);

    private void Restart(ClockReport report, long now)
    {
        start = Math.Max(0, report.Seconds);
        since = now;
        running = report.Running;
        limit = start + (report.Running ? report.MaxAhead : 0);
    }

    /// <summary>Takes a new report. One within a second of what is shown keeps counting smoothly instead of jumping.</summary>
    public void Update(ClockReport report, long now)
    {
        int shown = Seconds(now), told = Math.Max(0, report.Seconds);
        if (report.Running && NextTick(now) is not null && Math.Abs(shown - told) <= 1) limit = Math.Max(shown, told + report.MaxAhead);
        else Restart(report, now);
    }

    public int Seconds(long now) => running ? Math.Min(limit, start + Elapsed(now)) : start;

    /// <summary>When the shown value changes next; null when it has stopped.</summary>
    public long? NextTick(long now) => running && start + Elapsed(now) < limit ? since + (Elapsed(now) + 1) * 1000L : null;

    public string Text(long now)
    {
        var s = Seconds(now);
        return s < 3600 ? $"{s / 60}:{s % 60:00}" : $"{s / 3600}:{s / 60 % 60:00}:{s % 60:00}";
    }

    private int Elapsed(long now) => (int)Math.Max(0, (now - since) / 1000);
}

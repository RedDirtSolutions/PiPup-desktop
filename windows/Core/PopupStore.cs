namespace PiPupDesktop;

/// <summary>Draws popups. The app implements this with windows; tests with a recorder.</summary>
public interface IPopupPresenter
{
    /// <summary>Open a window for a popup that was not on screen.</summary>
    void Show(PopupEntry popup);
    /// <summary>Draw new content in the popup's existing window, at rest.</summary>
    void Redraw(PopupEntry popup);
    /// <summary>Same content was sent again: only timers, clock and callback changed.</summary>
    void Refresh(PopupEntry popup);
    void Remove(PopupEntry popup, RemovalReason reason);
}

/// <param name="Key">Popups without an id share the empty key and replace each other.</param>
/// <param name="ShownAt">On <see cref="Environment.TickCount64"/>'s clock.</param>
public sealed record PopupEntry(string Key, PopupProps Props, long ShownAt);

public enum RemovalReason { Expired, Cancelled, Button, Closed }

public abstract record PopupEvent(string? Id)
{
    public sealed record Shown(string? Id) : PopupEvent(Id);
    public sealed record Replaced(string? Id) : PopupEvent(Id);
    public sealed record Removed(string? Id, RemovalReason Reason) : PopupEvent(Id);
}

/// <summary>Which popups are on screen, in stacking order (last is on top), and for how long. Not thread-safe.</summary>
public sealed class PopupStore
{
    private readonly List<PopupEntry> entries = [];
    private readonly Dictionary<string, CancellationTokenSource> timers = [];

    public IReadOnlyList<PopupEntry> Entries => entries;
    public (PopupProps Props, DateTime At)? Last { get; private set; }
    public int ShownCount { get; private set; }
    public IPopupPresenter? Presenter { get; set; }
    public event Action<PopupEvent>? Changed;
    /// <summary>While paused, popups are accepted and remembered but not drawn.</summary>
    public bool IsPaused { get; set; }

    internal static string Key(string? id) => id ?? "";

    public void Notify(PopupProps props)
    {
        Last = (props, DateTime.UtcNow);
        if (IsPaused) return;
        var key = Key(props.Id);
        var index = entries.FindIndex(e => e.Key == key);

        if (index >= 0 && key != "" && entries[index].Props.SameContent(props))
        {
            entries[index] = entries[index] with { Props = props };
            Schedule(entries[index]);
            Presenter?.Refresh(entries[index]);
            return;
        }

        var entry = new PopupEntry(key, props, Environment.TickCount64);
        if (index >= 0 && !props.BringToFront)
        {
            entries[index] = entry;
            Presenter?.Redraw(entry);
        }
        else
        {
            if (index >= 0)
            {
                var old = entries[index];
                entries.RemoveAt(index);
                Presenter?.Remove(old, RemovalReason.Cancelled);
            }
            entries.Add(entry);
            Presenter?.Show(entry);
        }
        ShownCount++;
        Schedule(entry);
        Changed?.Invoke(index < 0 ? new PopupEvent.Shown(props.Id) : new PopupEvent.Replaced(props.Id));
    }

    public bool Remove(string? id, RemovalReason reason)
    {
        var key = Key(id);
        var index = entries.FindIndex(e => e.Key == key);
        if (index < 0) return false;
        if (timers.Remove(key, out var timer)) timer.Cancel();
        var entry = entries[index];
        entries.RemoveAt(index);
        Presenter?.Remove(entry, reason);
        Changed?.Invoke(new PopupEvent.Removed(entry.Props.Id, reason));
        return true;
    }

    public void RemoveAll(RemovalReason reason)
    {
        foreach (var entry in entries.ToArray()) Remove(entry.Key, reason);
    }

    private async void Schedule(PopupEntry entry)
    {
        if (timers.Remove(entry.Key, out var old)) old.Cancel();
        if (entry.Props.Indefinite) return;
        var stop = timers[entry.Key] = new();
        var end = Environment.TickCount64 + entry.Props.Duration * 1000L;
        try
        {
            // timers stand still while the PC sleeps and this clock does not, so look at it regularly
            while (end - Environment.TickCount64 is > 0 and var left) await Task.Delay((int)Math.Min(left, 15_000), stop.Token);
        }
        catch (OperationCanceledException) { return; }
        if (!stop.IsCancellationRequested) Remove(entry.Key, RemovalReason.Expired);
    }
}

using System.Net.Http.Headers;

namespace PiPupDesktop;

/// <summary>
/// Sends state changes to Home Assistant's webhook, in order and one at a time.
///
/// Home Assistant also reads <c>/state</c> every minute, so a push that cannot be delivered is retried once and
/// then dropped.
/// </summary>
public sealed class Pusher(Func<Uri, byte[], Task<int>>? transport = null, TimeSpan? retryDelay = null)
{
    public sealed record Report(string Event, int? Status, string? Error, DateTime At);

    private const int MaxPending = 16;
    private static readonly HttpClient Client = new(new SocketsHttpHandler { UseProxy = false, UseCookies = false, AllowAutoRedirect = false })
    {
        Timeout = TimeSpan.FromSeconds(5),
    };

    private readonly Func<Uri, byte[], Task<int>> transport = transport ?? Post;
    private readonly TimeSpan retryDelay = retryDelay ?? TimeSpan.FromSeconds(2);
    private readonly Queue<(Uri Url, string Event, byte[] Body)> pending = new();
    private bool draining;

    /// <summary>How the most recent attempt went.</summary>
    public Report? Last { get; private set; }

    public void Push(Uri url, string name, byte[] body)
    {
        lock (pending)
        {
            if (pending.Count >= MaxPending) pending.Dequeue();
            pending.Enqueue((url, name, body));
            if (draining) return;
            draining = true;
        }
        _ = Task.Run(Drain);
    }

    private bool TryTake(out (Uri Url, string Event, byte[] Body) item)
    {
        lock (pending)
        {
            if (pending.TryDequeue(out item)) return true;
            draining = false;
            return false;
        }
    }

    private bool IsIdle { get { lock (pending) return pending.Count == 0; } }

    private async Task Drain()
    {
        while (TryTake(out var item))
        {
            // a 4xx would be refused again, and a newer push already carries newer state
            if (await Try(item) is >= 200 and < 500 || !IsIdle) continue;
            await Task.Delay(retryDelay);
            if (IsIdle) await Try(item);
        }
    }

    private async Task<int?> Try((Uri Url, string Event, byte[] Body) item)
    {
        try
        {
            var status = await transport(item.Url, item.Body);
            Last = new(item.Event, status, status is >= 200 and < 300 ? null : $"HTTP {status}", DateTime.UtcNow);
            return status;
        }
        catch (Exception e)
        {
            Last = new(item.Event, null, e is OperationCanceledException ? "no answer" : e.Message, DateTime.UtcNow);
            return null;
        }
    }

    /// <summary>Button presses use the same transport, but are never retried: a press must not arrive twice.</summary>
    public async Task<bool> SendOnce(Uri url, byte[] body)
    {
        try { return await transport(url, body) is >= 200 and < 300; }
        catch (Exception) { return false; }
    }

    private static async Task<int> Post(Uri url, byte[] body)
    {
        using var content = new ByteArrayContent(body);
        content.Headers.ContentType = new MediaTypeHeaderValue("application/json");
        using var reply = await Client.PostAsync(url, content);
        return (int)reply.StatusCode;
    }
}

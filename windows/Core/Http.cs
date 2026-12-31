using System.Net;
using System.Text;
using System.Text.Json.Nodes;
using Microsoft.AspNetCore.Builder;
using Microsoft.AspNetCore.Hosting;
using Microsoft.AspNetCore.Http;
using Microsoft.Extensions.DependencyInjection;
using Microsoft.Extensions.Hosting;

namespace PiPupDesktop;

/// <param name="Headers">Names are lower case.</param>
/// <param name="RemoteAddress">Numeric address of the sender, without interface scope or IPv4 mapping.</param>
public sealed record Request(string Method, string Path, IReadOnlyDictionary<string, string> Query, IReadOnlyDictionary<string, string> Headers,
                             byte[] Body, string RemoteAddress);

public sealed record Reply(int Status, string ContentType, byte[] Body)
{
    public static Reply Text(int status, string message) => new(status, "text/plain; charset=utf-8", Encoding.UTF8.GetBytes(message));
    public static Reply Json(JsonObject value, int status = 200) => new(status, "application/json", Device.Encode(value));
    internal static Reply Invalid(string message) => Text(400, "invalid request: " + message);
}

/// <summary><c>multipart/form-data</c>: text fields plus the uploaded snapshot.</summary>
internal sealed record MultipartForm(Dictionary<string, string> Fields, Dictionary<string, byte[]> Files)
{
    public static MultipartForm Parse(byte[] body, string contentType)
    {
        if (Parameter("boundary", contentType) is not { Length: > 0 } boundary) throw new ProtocolException("multipart body without a boundary");
        var form = new MultipartForm([], []);
        // a leading CRLF makes the first delimiter look like every other one
        ReadOnlySpan<byte> data = (byte[])[13, 10, .. body], delimiter = Encoding.UTF8.GetBytes("\r\n--" + boundary);
        var start = data.IndexOf(delimiter);
        if (start < 0) throw new ProtocolException("empty multipart body");
        data = data[(start + delimiter.Length)..];
        for (int next; (next = data.IndexOf(delimiter)) >= 0; data = data[(next + delimiter.Length)..]) form.Add(data[..next]);
        return form;
    }

    private void Add(ReadOnlySpan<byte> part)
    {
        var split = part.IndexOf("\r\n\r\n"u8);
        if (split < 0) throw new ProtocolException("malformed multipart part");
        var disposition = Encoding.UTF8.GetString(part[..split]).Split("\r\n")
            .FirstOrDefault(l => l.StartsWith("content-disposition:", StringComparison.OrdinalIgnoreCase)) ?? "";
        if (Parameter("name", disposition) is not { } name) return;
        var content = part[(split + 4)..];
        if (Parameter("filename", disposition) is not null) Files[name] = content.ToArray();
        else Fields[name] = Encoding.UTF8.GetString(content);
    }

    private static string? Parameter(string name, string header) => header.Split(';').Skip(1).Select(p => p.Split('=', 2))
        .FirstOrDefault(p => p.Length == 2 && p[0].Trim().Equals(name, StringComparison.OrdinalIgnoreCase))?[1].Trim(' ', '"', '\t');
}

/// <summary>The device's web server.</summary>
/// <param name="handler">Called on any thread.</param>
/// <param name="onlyThisPc">For tests, so that Windows Firewall has nothing to ask about.</param>
public sealed class HttpServer(int preferredPort, Func<Request, Task<Reply>> handler, bool onlyThisPc = false)
{
    public const int DefaultPort = 7979;
    private const int MaxBody = 256 * 1024, MaxUpload = 32 * 1024 * 1024;

    private WebApplication? app;

    /// <summary>
    /// Tries the usual port first, then its neighbours, then any free one. Home Assistant follows the announced
    /// port. Returns the port.
    /// </summary>
    public async Task<int> Start()
    {
        for (var attempt = 0; ; attempt++)
        {
            var port = preferredPort != 0 && attempt < 5 ? preferredPort + attempt : 0;
            var candidate = Build(port);
            try
            {
                await candidate.StartAsync();
                app = candidate;
                return new Uri(candidate.Urls.First().Replace("[::]", "localhost").Replace("0.0.0.0", "localhost")).Port;
            }
            catch (IOException) when (port != 0) { await candidate.DisposeAsync(); }
        }
    }

    public async Task Stop()
    {
        if (app is null) return;
        using var soon = new CancellationTokenSource(500);
        try { await app.StopAsync(soon.Token); } catch (OperationCanceledException) { }
        await app.DisposeAsync();
        app = null;
    }

    private WebApplication Build(int port)
    {
        // the empty builder reads no configuration, so nothing in the environment can change what is served
        var builder = WebApplication.CreateEmptyBuilder(new());
        builder.WebHost.UseKestrelCore().ConfigureKestrel(o =>
        {
            o.AddServerHeader = false;
            o.Limits.MaxConcurrentConnections = 64;
            o.Limits.MaxRequestBodySize = MaxUpload;
            // longer than Home Assistant keeps idle connections (15 s), so it is never us who closes one just as it is being reused
            o.Limits.KeepAliveTimeout = TimeSpan.FromSeconds(75);
            if (onlyThisPc) o.Listen(IPAddress.Loopback, port);
            else o.ListenAnyIP(port);
        });
        // Home Assistant keeps its connection open, and nobody wants to wait for that when quitting
        builder.Services.Configure<HostOptions>(o => o.ShutdownTimeout = TimeSpan.FromMilliseconds(500));
        var built = builder.Build();
        built.Run(Serve);
        return built;
    }

    private async Task Serve(HttpContext context)
    {
        Reply reply;
        try { reply = await Read(context.Request) is { } request ? await handler(request) : tooLarge; }
        catch (BadHttpRequestException e) { reply = e.StatusCode == 413 ? tooLarge : Reply.Invalid("bad request"); }
        context.Response.StatusCode = reply.Status;
        context.Response.ContentType = reply.ContentType;
        context.Response.ContentLength = reply.Body.Length;
        if (reply == tooLarge) context.Response.Headers.Connection = "close";
        await context.Response.Body.WriteAsync(reply.Body);
    }

    private static readonly Reply tooLarge = Reply.Text(413, "body too large");

    private static async Task<Request?> Read(HttpRequest r)
    {
        var upload = r.ContentType?.StartsWith("multipart/form-data", StringComparison.OrdinalIgnoreCase) == true;
        var most = upload ? MaxUpload : MaxBody;
        if (r.ContentLength > most) return null;
        using var body = new MemoryStream();
        var buffer = new byte[64 * 1024];
        for (int n; (n = await r.Body.ReadAsync(buffer)) > 0;)
        {
            if (body.Length + n > most) return null;
            body.Write(buffer, 0, n);
        }
        return new(r.Method, r.Path, r.Query.ToDictionary(p => p.Key, p => p.Value.FirstOrDefault() ?? ""),
                   r.Headers.ToDictionary(h => h.Key.ToLowerInvariant(), h => h.Value.ToString()), body.ToArray(),
                   Normalized(r.HttpContext.Connection.RemoteIpAddress));
    }

    /// <summary>"10.0.0.5" for 10.0.0.5 and ::ffff:10.0.0.5 alike, and no "%12" behind an IPv6 address.</summary>
    internal static string Normalized(IPAddress? address) => address switch
    {
        null => "",
        { IsIPv4MappedToIPv6: true } => address.MapToIPv4().ToString(),
        _ => address.ToString().Split('%')[0],
    };
}

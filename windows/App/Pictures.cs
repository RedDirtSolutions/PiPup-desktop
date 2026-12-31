using System.Net.Http.Headers;
using System.Runtime.InteropServices.WindowsRuntime;
using System.Text;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Imaging;
using Windows.Graphics.Imaging;
using Windows.Storage.Streams;

namespace PiPupDesktop;

/// <summary>Requests to the addresses a sender puts in a popup.</summary>
internal static class Web
{
    public const int MaxPicture = 32 * 1024 * 1024;

    /// <summary>Never answers from a cache: a snapshot has to be the current one.</summary>
    public static readonly HttpClient Client = new(new SocketsHttpHandler { UseCookies = false })
    {
        Timeout = TimeSpan.FromSeconds(10), MaxResponseContentBufferSize = MaxPicture,
    };

    /// <summary>Takes apart <c>http://user:pass@camera/</c>. Null when it is no web address.</summary>
    public static (Uri Url, string? User, string? Password)? Address(string text)
    {
        if (!Uri.TryCreate(text, UriKind.Absolute, out var url) || url.Scheme is not ("http" or "https")) return null;
        if (url.UserInfo == "") return (url, null, null);
        var login = url.UserInfo.Split(':', 2);
        return (new UriBuilder(url) { UserName = "", Password = "" }.Uri, Uri.UnescapeDataString(login[0]), Uri.UnescapeDataString(login.ElementAtOrDefault(1) ?? ""));
    }

    /// <summary>Credentials inside the address go into a header.</summary>
    public static HttpRequestMessage? Request(string text, HttpMethod method)
    {
        if (Address(text) is not { } address) return null;
        var request = new HttpRequestMessage(method, address.Url);
        if (address.User is not null)
            request.Headers.Authorization = new("Basic", Convert.ToBase64String(Encoding.UTF8.GetBytes($"{address.User}:{address.Password}")));
        request.Headers.CacheControl = new CacheControlHeaderValue { NoCache = true };
        return request;
    }

    public static async Task<byte[]?> Fetch(string text)
    {
        try
        {
            using var request = Request(text, HttpMethod.Get);
            if (request is null) return null;
            using var reply = await Client.SendAsync(request);
            return reply.IsSuccessStatusCode ? await reply.Content.ReadAsByteArrayAsync() : null;
        }
        catch (Exception e) when (e is HttpRequestException or OperationCanceledException) { return null; }
    }
}

/// <summary>A picture, scaled down while decoding so a 20 MP snapshot does not fill memory.</summary>
/// <param name="Aspect">Height divided by width.</param>
internal sealed record Picture(ImageSource Source, double Aspect)
{
    private const int MaxSide = 3840;

    public static async Task<Picture?> Fetch(string uri) => await Web.Fetch(uri) is { } data ? await Decode(data) : null;

    public static async Task<Picture?> Decode(byte[] data)
    {
        try
        {
            if (await Measure(data) is not { Width: > 0, Height: > 0 } size) return await Drawing(data);
            var bitmap = new BitmapImage();
            // one side is enough, the other follows
            if (Math.Max(size.Width, size.Height) > MaxSide)
                if (size.Width > size.Height) bitmap.DecodePixelWidth = MaxSide;
                else bitmap.DecodePixelHeight = MaxSide;
            using var stream = await Stream(data);
            await bitmap.SetSourceAsync(stream);
            return new(bitmap, (double)size.Height / size.Width);
        }
        catch (Exception) { return null; }  // whatever the decoder made of it, it is not a picture
    }

    private static async Task<Picture?> Drawing(byte[] data)
    {
        if (!Encoding.UTF8.GetString(data, 0, Math.Min(data.Length, 1000)).Contains("<svg")) return null;
        var drawing = new SvgImageSource();
        using var stream = await Stream(data);
        return await drawing.SetSourceAsync(stream) == SvgImageSourceLoadStatus.Success ? new(drawing, 1) : null;
    }

    /// <summary>The size a picture will have, without unpacking it. Null when it is not one.</summary>
    public static async Task<(int Width, int Height)?> Measure(byte[] data)
    {
        try
        {
            using var stream = await Stream(data);
            var decoder = await BitmapDecoder.CreateAsync(stream);
            return ((int)decoder.OrientedPixelWidth, (int)decoder.OrientedPixelHeight);
        }
        catch (Exception) { return null; }
    }

    private static async Task<InMemoryRandomAccessStream> Stream(byte[] data)
    {
        var stream = new InMemoryRandomAccessStream();
        await stream.WriteAsync(data.AsBuffer());
        stream.Seek(0);
        return stream;
    }
}

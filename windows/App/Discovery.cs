using System.Net;
using System.Net.NetworkInformation;
using System.Net.Sockets;
using System.Runtime.InteropServices;
using System.Text;
using Windows.Devices.Enumeration;

namespace PiPupDesktop;

/// <summary>Announces this PC on the network (<c>_pipup._tcp</c>), which is how Home Assistant finds it.</summary>
internal sealed class Announcer
{
    private const uint Pending = 9506;

    [StructLayout(LayoutKind.Sequential)]
    private struct ServiceRequest { public uint Version, Interface; public nint Instance, Callback, Context, Credentials; public int Unicast; }

    [DllImport("dnsapi", CharSet = CharSet.Unicode)]
    private static extern nint DnsServiceConstructInstance(string name, string host, nint ip4, nint ip6, ushort port, ushort priority, ushort weight,
                                                           uint count, string[] keys, string[] values);
    [DllImport("dnsapi")] private static extern void DnsServiceFreeInstance(nint instance);
    [DllImport("dnsapi")] private static extern uint DnsServiceRegister(ref ServiceRequest request, nint cancel);
    [DllImport("dnsapi")] private static extern uint DnsServiceDeRegister(ref ServiceRequest request, nint cancel);
    private delegate void Completed(uint status, nint context, nint instance);

    private readonly SemaphoreSlim turn = new(1);
    private readonly Completed completed;  // kept here, because Windows holds a pointer to it
    private TaskCompletionSource? answer;
    private ServiceRequest? current;
    private (string Name, int Port, string[] Keys, string[] Values)? wanted;
    private int changes;

    public Announcer()
    {
        completed = (_, _, instance) =>
        {
            if (instance != 0) DnsServiceFreeInstance(instance);
            answer?.TrySetResult();
        };
        NetworkChange.NetworkAddressChanged += async (_, _) =>
        {
            // a new network comes with several of these in a row
            var mine = Interlocked.Increment(ref changes);
            await Task.Delay(2000);
            if (mine == Volatile.Read(ref changes)) await Register();
        };
    }

    public Task Announce(string id, string name, string version, int port)
    {
        // a dot would end the name, and 63 bytes is the most it can have
        var label = "PiPup-desktop " + name.Replace('.', ' ').Replace('\\', ' ');
        while (Encoding.UTF8.GetByteCount(label) > 63) label = label[..^(char.IsLowSurrogate(label[^1]) ? 2 : 1)];
        wanted = (label.TrimEnd(), port, ["id", "name", "version"], [id, name[..Math.Min(80, name.Length)], version]);
        return Register();
    }

    private async Task Register()
    {
        await turn.WaitAsync();
        try
        {
            await Withdraw();
            if (wanted is not { } w) return;
            var request = new ServiceRequest
            {
                Version = 1, Callback = Marshal.GetFunctionPointerForDelegate(completed),
                Instance = DnsServiceConstructInstance($"{w.Name}._pipup._tcp.local", $"{Environment.MachineName}.local", 0, 0, (ushort)w.Port, 0, 0,
                                                       (uint)w.Keys.Length, w.Keys, w.Values),
            };
            if (await Finish(() => DnsServiceRegister(ref request, 0))) current = request;
            else DnsServiceFreeInstance(request.Instance);
        }
        finally { turn.Release(); }
    }

    private async Task Withdraw()
    {
        if (current is not { } old) return;
        current = null;
        await Finish(() => DnsServiceDeRegister(ref old, 0));
        DnsServiceFreeInstance(old.Instance);
    }

    /// <summary>False when Windows refused to begin.</summary>
    private async Task<bool> Finish(Func<uint> begin)
    {
        answer = new(TaskCreationOptions.RunContinuationsAsynchronously);
        if (begin() != Pending) return false;
        await Task.WhenAny(answer.Task, Task.Delay(5000));
        return true;
    }

    public async Task Stop()
    {
        wanted = null;
        await Register();
    }
}

/// <summary>Finds Home Assistant on the network, to offer a link to the right page.</summary>
internal sealed class HomeAssistantFinder
{
    private const string Text = "System.Devices.Dnssd.TextAttributes";
    private readonly DeviceWatcher watcher = DeviceInformation.CreateWatcher(
        "System.Devices.AepService.ProtocolId:={4526e8c1-8aac-4153-9b16-55e86ada0e54} AND "
        + "System.Devices.Dnssd.Domain:=\"local\" AND System.Devices.Dnssd.ServiceName:=\"_home-assistant._tcp\"",
        [Text], DeviceInformationKind.AssociationEndpointService);

    /// <summary>The page where discovered devices are listed. Called on any thread.</summary>
    public event Action<Uri>? Found;

    public void Start()
    {
        watcher.Added += (_, e) => Look(e.Properties);
        watcher.Updated += (_, e) => Look(e.Properties);
        watcher.Start();
    }

    public void Stop() { if (watcher.Status is DeviceWatcherStatus.Started or DeviceWatcherStatus.EnumerationCompleted) watcher.Stop(); }

    private void Look(IReadOnlyDictionary<string, object> properties)
    {
        if (properties.GetValueOrDefault(Text) is not string[] texts) return;
        foreach (var key in new[] { "internal_url=", "base_url=" })
            if (texts.FirstOrDefault(t => t.StartsWith(key) && t.Length > key.Length) is { } text && Web.Address(text[key.Length..]) is { } address)
            {
                Found?.Invoke(new(address.Url, "/config/integrations/dashboard"));
                return;
            }
    }
}

internal static class Network
{
    /// <summary>This PC's IPv4 addresses on real networks, for adding it to Home Assistant by hand.</summary>
    public static List<string> Addresses() =>
    [
        .. NetworkInterface.GetAllNetworkInterfaces()
            .Where(n => n.OperationalStatus == OperationalStatus.Up && n.NetworkInterfaceType != NetworkInterfaceType.Loopback)
            .Select(n => n.GetIPProperties())
            // a network of virtual machines has no way out
            .Where(p => p.GatewayAddresses.Any(g => !g.Address.Equals(IPAddress.Any)))
            .SelectMany(p => p.UnicastAddresses).Where(a => a.Address.AddressFamily == AddressFamily.InterNetwork).Select(a => a.Address.ToString()),
    ];
}

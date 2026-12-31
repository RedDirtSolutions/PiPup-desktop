using Microsoft.UI.Xaml;

namespace PiPupDesktop;

public sealed partial class App : Application
{
    private AppModel model = null!;
    private TrayIcon tray = null!;
    private SettingsWindow? settings;
    private SetupWindow? setup;

    public App()
    {
        InitializeComponent();
#if DEBUG
        UnhandledException += (_, e) => Console.Error.WriteLine("XAML: " + e.Message + " " + e.Exception);
        AppDomain.CurrentDomain.UnhandledException += (_, e) => Console.Error.WriteLine("CLR: " + e.ExceptionObject);
#endif
        // it lives beside the clock, with or without a window
        DispatcherShutdownMode = DispatcherShutdownMode.OnExplicitShutdown;
    }

    protected override async void OnLaunched(LaunchActivatedEventArgs args)
    {
        // opening it again shows the settings of the copy that is running
        var name = "PiPup-desktop" + TestOverrides.Suite;
        var opened = new EventWaitHandle(false, EventResetMode.AutoReset, name, out var isFirst);
        // the installer asks the running copy to leave before it replaces it
        var mustQuit = Environment.GetCommandLineArgs().Contains("--quit");
        var left = new EventWaitHandle(false, EventResetMode.AutoReset, name + " quit");
        if (!isFirst || mustQuit)
        {
            if (!mustQuit) opened.Set();
            else if (!isFirst)
            {
                left.Set();
                opened.Dispose();
                // the name is gone as soon as the other copy is
                for (var i = 0; i < 100 && EventWaitHandle.TryOpenExisting(name, out var still); i++)
                {
                    still.Dispose();
                    await Task.Delay(100);
                }
            }
            Exit();
            return;
        }
        var queue = Microsoft.UI.Dispatching.DispatcherQueue.GetForCurrentThread();
        ThreadPool.RegisterWaitForSingleObject(opened, (_, _) => queue.TryEnqueue(ShowSettings), null, -1, false);
        ThreadPool.RegisterWaitForSingleObject(left, (_, _) => queue.TryEnqueue(Quit), null, -1, true);

        var system = new SystemWindow();
        model = new(system);
        tray = new(system, () => model.Menu(ShowSettings, Quit));
        model.Changed += ShowState;
        ShowState();
        await model.Start();
        if (!model.Preferences.DidSetUp && TestOverrides.Suite is null) ShowSetup();
    }

    private void ShowState() => tray.Show(model.PausedUntil is null ? "PiPup-desktop" : "Paused",
        model.PausedUntil is { } until ? $"PiPup-desktop: paused until {until:t}" : "PiPup-desktop");

    private void ShowSettings()
    {
        if (settings is null)
        {
            settings = new(model);
            settings.Closed += (_, _) => settings = null;
        }
        Front(settings);
    }

    private void ShowSetup()
    {
        setup = new(model);
        setup.Closed += (_, _) =>
        {
            setup = null;
            model.Preferences.DidSetUp = true;
        };
        Front(setup);
    }

    private static void Front(Window window)
    {
        window.Activate();
        Native.SetForegroundWindow(WinRT.Interop.WindowNative.GetWindowHandle(window));
    }

    /// <summary>The windows are going away, and what they are made of must be left alone.</summary>
    internal static bool IsEnding { get; private set; }

    internal async void Quit()
    {
        tray.Remove();
        model.DismissAll();
        await model.Stop();
        if (TestOverrides.Suite is not null)
        {
            // WebView2 lets go of its files a little later
            for (var i = 0; i < 20 && Directory.Exists(Preferences.Folder); i++)
            {
                try { Directory.Delete(Preferences.Folder, true); }
                catch (Exception e) when (e is IOException or UnauthorizedAccessException) { await Task.Delay(200); }
            }
        }
        IsEnding = true;
        Exit();
    }
}

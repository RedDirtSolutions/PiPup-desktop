using System.ComponentModel;
using System.Diagnostics;
using System.Globalization;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Windows.Media.SpeechSynthesis;

namespace PiPupDesktop;

/// <param name="Id">Null for the system's own choice.</param>
internal sealed record Choice(string? Id, string Name);

public sealed partial class SettingsWindow : Window
{
    private readonly AppModel model;
    private readonly Preferences preferences;
    /// <summary>Set while the controls take over a setting, so that they do not write it back.</summary>
    private bool isFilling = true;

    internal SettingsWindow(AppModel model)
    {
        InitializeComponent();
        this.model = model;
        preferences = model.Preferences;
        Windows.Fit(this, 620, 760, Root);
        VersionText.Text = "Version " + AppModel.AppVersion;

        Switch(RememberSwitch, p => p.RememberPlacements, (p, on) => p.RememberPlacements = on);
        Switch(EscapeSwitch, p => p.EscapeDismisses, (p, on) => p.EscapeDismisses = on);
        Switch(MuteSwitch, p => p.MuteAll, (p, on) => p.MuteAll = on);
        Switch(VolumeSwitch, p => p.AllowVolume, (p, on) => p.AllowVolume = on);
        Switch(PlaybackSwitch, p => p.AllowPlayback, (p, on) => p.AllowPlayback = on);
        Switch(DisplaySwitch, p => p.AllowDisplay, (p, on) => p.AllowDisplay = on);
        Switch(AppsSwitch, p => p.AllowApps, (p, on) => p.AllowApps = on);
        Switch(TrustedSwitch, p => p.OnlyTrusted, (p, on) => p.OnlyTrusted = on);
        LoginSwitch.IsOn = OpenAtLogin.IsOn;
        LoginSwitch.Toggled += (_, _) => OpenAtLogin.IsOn = LoginSwitch.IsOn;

        Windows.EditName(NameBox, model);
        LookBox.SelectionChanged += (_, _) => { if (!isFilling) preferences.Look = (Look)LookBox.SelectedIndex; };
        ScreenBox.SelectionChanged += (_, _) => { if (!isFilling && ScreenBox.SelectedItem is Choice c) preferences.Screen = c.Id!; };
        SizeSlider.ValueChanged += (_, _) => { if (!isFilling) preferences.SizeFactor = SizeSlider.Value / 100; };

        ChimeBox.ItemsSource = Sounds.Chimes;
        ChimeBox.SelectionChanged += (_, _) =>
        {
            if (isFilling || ChimeBox.SelectedItem is not string chime) return;
            preferences.Chime = chime;
            model.Sounds.PlayChime();
        };
        VoiceBox.ItemsSource = Voices();
        VoiceBox.SelectionChanged += (_, _) =>
        {
            if (isFilling || VoiceBox.SelectedItem is not Choice voice) return;
            preferences.Voice = voice.Id;
            SpeakSample();
        };
        Volume(ChimeSlider, v => preferences.SoundVolume = v, model.Sounds.PlayChime);
        Volume(VoiceSlider, v => preferences.SpeechVolume = v, SpeakSample);

        ResetButton.Click += (_, _) => model.ResetPlacements();
        TestButton.Click += (_, _) => model.ShowTest();
        ForgetButton.Click += async (_, _) =>
        {
            var ask = new ContentDialog
            {
                XamlRoot = Root.XamlRoot, Title = "Forget Home Assistant?", PrimaryButtonText = "Forget", CloseButtonText = "Cancel",
                DefaultButton = ContentDialogButton.Close,
                Content = "Popups stop until it connects again.",
            };
            if (await ask.ShowAsync() == ContentDialogResult.Primary) model.Device.ForgetPairing();
        };
        LicenceButton.Click += (_, _) =>
            Process.Start(new ProcessStartInfo("notepad.exe") { ArgumentList = { Path.Combine(AppContext.BaseDirectory, "COPYING.LGPLv2.1") } })?.Dispose();

        void Changed(object? sender, PropertyChangedEventArgs e) => Fill();
        preferences.PropertyChanged += Changed;
        model.Changed += Fill;
        Closed += (_, _) =>
        {
            preferences.PropertyChanged -= Changed;
            model.Changed -= Fill;
        };
        Fill();
        _ = FillScreens();
    }

    private void Switch(ToggleSwitch control, Func<Preferences, bool> read, Action<Preferences, bool> write)
    {
        control.Tag = read;
        control.Toggled += (_, _) => { if (!isFilling) write(preferences, control.IsOn); };
    }

    /// <summary>Lets the person hear the volume when they let go of the slider.</summary>
    private void Volume(Slider slider, Action<double> write, Action sample)
    {
        slider.ValueChanged += (_, _) => { if (!isFilling) write(slider.Value / 100); };
        slider.AddHandler(UIElement.PointerCaptureLostEvent, new PointerEventHandler((_, _) => sample()), true);
        slider.KeyUp += (_, _) => sample();
    }

    private void Fill()
    {
        isFilling = true;
        foreach (var control in new[] { RememberSwitch, EscapeSwitch, MuteSwitch, VolumeSwitch, PlaybackSwitch, DisplaySwitch, AppsSwitch, TrustedSwitch })
            control.IsOn = ((Func<Preferences, bool>)control.Tag)(preferences);
        LookBox.SelectedIndex = (int)preferences.Look;
        SizeSlider.Value = Math.Round(preferences.SizeFactor * 100);
        SizeText.Text = $"{SizeSlider.Value}%";
        ChimeBox.SelectedItem = preferences.Chime;
        ChimeSlider.Value = preferences.SoundVolume * 100;
        VoiceSlider.Value = preferences.SpeechVolume * 100;
        VoiceBox.SelectedItem = ((IEnumerable<Choice>)VoiceBox.ItemsSource).FirstOrDefault(v => v.Id == preferences.Voice)
            ?? ((IEnumerable<Choice>)VoiceBox.ItemsSource).First();
        foreach (var card in SoundCards.Children.OfType<Control>()) card.IsEnabled = !preferences.MuteAll;
        ResetButton.IsEnabled = preferences.Placements.Count > 0;
        ForgetButton.IsEnabled = model.Connection == Connection.Connected;
        Status.Show(model);
        var addresses = model.Port is { } port ? Network.Addresses().Select(a => $"{a}:{port}").ToArray() : [];
        AddressText.Text = model.Port is null ? "Not available" : addresses.Length == 0 ? "No network" : string.Join("\n", addresses);
        isFilling = false;
    }

    /// <summary>Connected displays, plus the chosen one while it is unplugged.</summary>
    private async Task FillScreens()
    {
        var list = new List<Choice> { new(Preferences.MainScreen, "Main display"), new(Preferences.PointerScreen, "Display with the pointer") };
        foreach (var screen in Screen.All()) list.Add(new(screen.Id, await screen.Name()));
        if (!list.Exists(c => c.Id == preferences.Screen)) list.Add(new(preferences.Screen, "Disconnected display"));
        isFilling = true;
        ScreenBox.ItemsSource = list;
        ScreenBox.SelectedItem = list.Find(c => c.Id == preferences.Screen);
        isFilling = false;
    }

    private void SpeakSample() => model.Sounds.Speak("Someone is at the front door", null, "");

    private static List<Choice> Voices() =>
    [
        new(null, "System voice"),
        .. SpeechSynthesizer.AllVoices.OrderBy(v => v.DisplayName)
            .Select(v => new Choice(v.Id, $"{v.DisplayName.Replace("Microsoft ", "")} ({CultureInfo.GetCultureInfo(v.Language).DisplayName})")),
    ];
}

/// <summary>Whether Home Assistant is connected, with a sign for it.</summary>
public sealed partial class ConnectionStatus : StackPanel
{
    private readonly FontIcon sign = new() { FontSize = 16 };
    private readonly TextBlock text = new() { TextWrapping = TextWrapping.Wrap, MaxWidth = 300, VerticalAlignment = VerticalAlignment.Center };

    public ConnectionStatus()
    {
        Orientation = Orientation.Horizontal;
        Spacing = 8;
        AutomationProperties.SetLiveSetting(text, Microsoft.UI.Xaml.Automation.Peers.AutomationLiveSetting.Polite);
        Children.Add(sign);
        Children.Add(text);
    }

    internal void Show(AppModel model)
    {
        var (glyph, brush, words) = model.Connection switch
        {
            Connection.Starting => ("\uE895", "TextFillColorSecondaryBrush", "Starting…"),
            Connection.Waiting => ("\uE823", "TextFillColorSecondaryBrush", "Not connected yet"),
            Connection.Connected => ("\uE73E", "SystemFillColorSuccessBrush", "Connected"),
            _ => ("\uE783", "SystemFillColorCriticalBrush", model.Failure!),
        };
        sign.Glyph = glyph;
        sign.Foreground = (Brush)Application.Current.Resources[brush];
        text.Text = words;
    }
}

/// <summary>What the settings and the setup window have in common.</summary>
internal static class Windows
{
    /// <summary>A size in Windows' scaled units, in the middle of the screen but never larger than it.</summary>
    public static void Fit(Window window, double width, double height, FrameworkElement content)
    {
        var screen = Screen.All()[0];
        var area = screen.Area;
        (width, height) = (Math.Min(width, area.Width - 40), Math.Min(height, area.Height - 40));
        var frame = screen.ToPixels(new(area.MidX - width / 2, area.MidY - height / 2, width, height));
        window.AppWindow.MoveAndResize(new(frame.Left, frame.Top, frame.Width, frame.Height));
        window.AppWindow.SetIcon(Path.Combine(AppContext.BaseDirectory, "Assets", "PiPup-desktop.ico"));
        window.AppWindow.TitleBar.PreferredTheme = Microsoft.UI.Windowing.TitleBarTheme.UseDefaultAppMode;
        window.Title ??= content.Name;
    }

    /// <summary>The name counts once the person is done typing it.</summary>
    public static void EditName(TextBox box, AppModel model)
    {
        void Save()
        {
            model.Rename(box.Text);
            box.Text = model.Preferences.DeviceName;
        }
        box.Text = model.Preferences.DeviceName;
        box.LostFocus += (_, _) => Save();
        box.KeyDown += (_, e) => { if (e.Key == global::Windows.System.VirtualKey.Enter) Save(); };
    }
}

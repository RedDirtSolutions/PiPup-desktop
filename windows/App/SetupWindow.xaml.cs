using Microsoft.UI.Xaml;

namespace PiPupDesktop;

/// <summary>First launch: name the PC, then wait for Home Assistant to add it.</summary>
public sealed partial class SetupWindow : Window
{
    private readonly AppModel model;
    private readonly HomeAssistantFinder finder = new();
    private Uri? page;

    internal SetupWindow(AppModel model)
    {
        InitializeComponent();
        this.model = model;
        Windows.Fit(this, 580, 560, Root);
        Windows.EditName(NameBox, model);
        finder.Found += url => DispatcherQueue.TryEnqueue(() =>
        {
            page = url;
            OpenButton.Visibility = Visibility.Visible;
        });
        finder.Start();
        OpenButton.Click += (_, _) => _ = global::Windows.System.Launcher.LaunchUriAsync(page);
        DoneButton.Click += (_, _) =>
        {
            model.Rename(NameBox.Text);
            OpenAtLogin.IsOn = LoginSwitch.IsOn;
            Close();
        };
        model.Changed += Fill;
        Closed += (_, _) =>
        {
            finder.Stop();
            model.Changed -= Fill;
        };
        Fill();
    }

    private void Fill()
    {
        Status.Show(model);
        var address = Network.Addresses().FirstOrDefault();
        ManualCard.Visibility = model.Port is null || address is null ? Visibility.Collapsed : Visibility.Visible;
        ManualText.Text = $"Add the PiPup integration with\nhost {address}, port {model.Port}";
    }
}

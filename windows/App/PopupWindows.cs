using System.ComponentModel;

namespace PiPupDesktop;

/// <summary>Puts popups on screen, one floating window each, stacks them and lets people drag them.</summary>
internal sealed class PopupWindows : IPopupPresenter
{
    private const uint WM_DISPLAYCHANGE = 0x7E, WM_SETTINGCHANGE = 0x1A;
    private static readonly global::Windows.UI.ViewManagement.UISettings Ui = new();

    private readonly Preferences preferences;
    /// <summary>Stacking order, oldest first.</summary>
    private readonly List<PopupPanel> panels = [];

    public IReadOnlyList<PopupPanel> Panels => panels;
    public Sounds Sounds { get; }
    public EscapeKey Escape { get; }

    public event Action<string>? CloseAsked;
    public event Action<PopupButton, string>? ButtonPressed;
    /// <summary>Key, milliseconds to the first picture, and what is wrong.</summary>
    public event Action<string, int?, string?>? MediaReported;
    /// <summary>A popup wants to be seen although the screen saver is running.</summary>
    public event Action? WakeWanted;

    public PopupWindows(Preferences preferences, Sounds sounds, SystemWindow system)
    {
        this.preferences = preferences;
        Sounds = sounds;
        Escape = new(system);
        Escape.Pressed += () =>
        {
            foreach (var panel in panels.Where(p => p.AnswersEscape).ToArray()) CloseAsked?.Invoke(panel.Key);
        };
        system.Received += (message, _, _) => { if (message is WM_DISPLAYCHANGE or WM_SETTINGCHANGE && panels.Count > 0) RedrawAll(); };
        preferences.PropertyChanged += PreferenceChanged;
    }

    // What the store asks for

    public void Show(PopupEntry popup)
    {
        if (panels.Find(p => p.Key == popup.Key) is { } old) Leave(old, PopupAnimation.None);
        if (popup.Props.DismissScreensaver) WakeWanted?.Invoke();
        var panel = new PopupPanel(popup.Key);
        Adopt(popup, panel);
        panel.Dropped += () => Dropped(panel);
        panel.Resized += Arrange;
        panel.View.CloseAsked += () => CloseAsked?.Invoke(panel.Key);
        panel.View.ButtonPressed += button => ButtonPressed?.Invoke(button, panel.Key);
        if (preferences.RememberPlacements && !popup.Props.CoversScreen && preferences.Placements.TryGetValue(popup.Key, out var saved)
            && Screen.All().Exists(s => s.Id == saved.Screen)) panel.Placement = saved;
        panel.ScreenId = panel.Placement?.Screen ?? ChosenScreen().Id;
        panels.Add(panel);
        Draw(panel);
        Arrange();
        Enter(panel);
        Sounds.Announce(popup.Props, popup.Key);
    }

    public void Redraw(PopupEntry popup)
    {
        if (panels.Find(p => p.Key == popup.Key) is not { } panel)
        {
            Show(popup);
            return;
        }
        SpeakIfNew(popup, panel);
        Adopt(popup, panel);
        Draw(panel);
        panel.StopMoving();
        panel.Target = null;
        panel.SetAlpha(panel.RestingAlpha);
        Arrange();
    }

    public void Refresh(PopupEntry popup)
    {
        if (panels.Find(p => p.Key == popup.Key) is not { } panel) return;
        SpeakIfNew(popup, panel);
        Adopt(popup, panel);
        if (panel.Countdown is not null) Draw(panel);
        ClaimEscape();
    }

    public void Remove(PopupEntry popup, RemovalReason reason)
    {
        if (panels.Find(p => p.Key == popup.Key) is not { } panel) return;
        if (reason is RemovalReason.Closed or RemovalReason.Button) Sounds.Stop(popup.Key);
        // the sender's animation belongs to a popup running out; anything else goes at once
        var quick = preferences.Look == Look.Native ? PopupAnimation.Fade : PopupAnimation.None;
        Leave(panel, reason == RemovalReason.Expired ? AnimationFor(panel) : quick);
        Arrange();
    }

    private static void Adopt(PopupEntry popup, PopupPanel panel)
    {
        panel.Entry = popup;
        panel.Countdown = Countdown.For(popup.Props);
        panel.View.Clock.Update(popup.Props.Clock);
    }

    /// <summary>Updates stay silent, except when there is something new to say.</summary>
    private void SpeakIfNew(PopupEntry popup, PopupPanel panel)
    {
        if (popup.Props.Tts != panel.Entry?.Props.Tts) Sounds.Speak(popup.Props.Tts, popup.Props.TtsLanguage, popup.Key);
    }

    private void ClaimEscape() => Escape.Claim(preferences.EscapeDismisses && panels.Exists(p => p.AnswersEscape));

    // Placing

    /// <summary>Forget where popups were dragged and line them up again.</summary>
    public void ResetPlacements()
    {
        preferences.Placements = new Dictionary<string, Placement>();
        foreach (var panel in panels.Where(p => p.Placement is not null))
        {
            panel.Placement = null;
            panel.ScreenId = ChosenScreen().Id;
        }
        RedrawAll();
    }

    private void Dropped(PopupPanel panel)
    {
        var frame = panel.Frame;
        var target = Screen.All().MaxBy(s => s.Overlap(frame))!;
        if (target.Overlap(frame) == 0) target = ChosenScreen();
        // measured in the units of the display it lands on, which can have another scale
        var size = panel.ContentSize;
        var at = target.FromPixels(frame);
        var box = new Box(at.X, at.MaxY - size.Height, size.Width, size.Height);
        panel.Placement = Placement.Of(PopupLayout.Keep(box, target.Area), target.Area, target.Id);
        // popups without an id share one slot, so there is nothing to remember them by
        if (preferences.RememberPlacements && panel.Key != "")
            preferences.Placements = new Dictionary<string, Placement>(preferences.Placements) { [panel.Key] = panel.Placement };
        if (panel.ScreenId != target.Id)
        {
            panel.ScreenId = target.Id;
            Draw(panel);
        }
        Arrange();
    }

    private Screen ChosenScreen() => Choose(Screen.All());

    private Screen Choose(List<Screen> screens)
    {
        if (preferences.Screen == Preferences.PointerScreen && Native.GetCursorPos(out var at)) return screens.Find(s => s.Contains(at)) ?? screens[0];
        return screens.Find(s => s.Id == preferences.Screen) ?? screens[0];
    }

    private Screen ScreenOf(PopupPanel panel, List<Screen> screens) => screens.Find(s => s.Id == panel.ScreenId) ?? Choose(screens);

    private void Arrange()
    {
        ClaimEscape();
        var screens = Screen.All();
        if (screens.Count == 0) return;
        foreach (var group in panels.GroupBy(p => ScreenOf(p, screens)))
        {
            var screen = group.Key;
            var lined = new List<PopupLayout.Item>();
            foreach (var panel in group.Where(p => !p.IsDragging && p.Entry is not null))
            {
                var props = panel.Entry!.Props;
                var size = panel.ContentSize;
                if (panel.Placement is { } placement) Move(panel, screen.ToPixels(placement.Frame(size, screen.Area)));
                else if (props.CoversScreen)
                    Move(panel, screen.ToPixels(new(screen.Full.MidX - size.Width / 2, screen.Full.MidY - size.Height / 2, size.Width, size.Height)));
                else lined.Add(new(panel.Key, size, props.Position, props.StackAxis));
            }
            var frames = PopupLayout.Arrange(lined, screen.Area, PopupLayout.Scale(screen.Area.Size) * preferences.SizeFactor);
            foreach (var panel in group) if (frames.TryGetValue(panel.Key, out var frame)) Move(panel, screen.ToPixels(frame));
        }
    }

    /// <summary>Popups already on screen glide to a new place; a changed size applies at once.</summary>
    private static void Move(PopupPanel panel, Native.Rect to)
    {
        if (panel.Target.Equals(to)) return;
        var from = panel.Frame;
        var glide = panel.IsShown && from.Width == to.Width && from.Height == to.Height && Ui.AnimationsEnabled;
        panel.Target = to;
        if (glide)
        {
            // takes over from a popup that is still fading in
            double alpha = panel.Alpha, rest = panel.RestingAlpha;
            panel.Animate(0.2, EaseBoth, t =>
            {
                panel.Frame = Between(from, to, t);
                panel.SetAlpha(alpha + (rest - alpha) * t);
            });
        }
        else
        {
            if (panel.IsShown) panel.StopMoving();
            panel.Frame = to;
            if (panel.IsShown) panel.SetAlpha(panel.RestingAlpha);
        }
    }

    // Drawing

    /// <summary>Settings changes apply to popups already on screen.</summary>
    private void PreferenceChanged(object? sender, PropertyChangedEventArgs e)
    {
        switch (e.PropertyName)
        {
            case nameof(Preferences.MuteAll):
                if (preferences.MuteAll) Sounds.StopAll();
                foreach (var panel in panels) panel.View.Media?.Follow(preferences.MuteAll);
                break;
            case nameof(Preferences.Screen):
                foreach (var panel in panels.Where(p => p.Placement is null)) panel.ScreenId = ChosenScreen().Id;
                RedrawAll();
                break;
            case nameof(Preferences.SizeFactor) or nameof(Preferences.Look): RedrawAll(); break;
            case nameof(Preferences.EscapeDismisses): ClaimEscape(); break;
        }
    }

    private void RedrawAll()
    {
        foreach (var panel in panels) Draw(panel);
        Arrange();
    }

    private void Draw(PopupPanel panel)
    {
        if (panel.Entry is not { } popup) return;
        var screens = Screen.All();
        if (screens.Count == 0) return;
        var screen = ScreenOf(panel, screens);
        var scale = PopupLayout.Scale(screen.Area.Size) * preferences.SizeFactor;
        PrepareMedia(panel, popup.Props.Media);
        panel.IsClickThrough = !popup.Props.Touch && popup.Props.Buttons.Count == 0;
        var room = popup.Props.CoversScreen ? screen.Full : screen.Area.Inset(PopupLayout.Margin * scale);
        // content is laid out in the units of the display its window is on
        if (!panel.IsShown) panel.Frame = screen.ToPixels(new(0, 0, 100, 100));
        panel.View.Draw(popup.Props, scale, screen.Scale, preferences.Look, panel.Countdown, room.Size);
    }

    /// <summary>Keeps a stream that is already running when only the text around it changed.</summary>
    private void PrepareMedia(PopupPanel panel, Media? media)
    {
        if (Equals(panel.View.Media?.Media, media)) return;
        panel.View.Media?.Stop();
        panel.View.Media = media is null ? null : new MediaModel(media, preferences.MuteAll);
        if (panel.View.Media is not { } model) return;
        model.FirstFrame += ms => MediaReported?.Invoke(panel.Key, ms, null);
        model.Failed += problem => MediaReported?.Invoke(panel.Key, null, problem);
        model.Start();
    }

    // Animation

    private PopupAnimation AnimationFor(PopupPanel panel)
    {
        var asked = panel.Entry?.Props.Animation?.ToLowerInvariant() switch
        {
            "none" => PopupAnimation.None,
            "fade" => PopupAnimation.Fade,
            "slide_left" => PopupAnimation.Left,
            "slide_right" => PopupAnimation.Right,
            "slide_top" => PopupAnimation.Top,
            "slide_bottom" => PopupAnimation.Bottom,
            _ => preferences.Look == Look.Native ? PopupAnimation.Fade : PopupAnimation.None,
        };
        return Ui.AnimationsEnabled || asked == PopupAnimation.None ? asked : PopupAnimation.Fade;
    }

    private void Enter(PopupPanel panel)
    {
        var animation = AnimationFor(panel);
        var rest = panel.Frame;
        var away = Away(animation, rest);
        double alpha = panel.RestingAlpha, first = animation switch { PopupAnimation.None => alpha, PopupAnimation.Fade => 0, _ => 0.6 * alpha };
        panel.SetAlpha(first);
        panel.Frame = away;
        panel.Reveal();
        if (animation == PopupAnimation.None) return;
        panel.Animate(0.22, EaseOut, t =>
        {
            panel.SetAlpha(first + (alpha - first) * t);
            if (animation != PopupAnimation.Fade) panel.Frame = Between(away, rest, t);
        });
    }

    private void Leave(PopupPanel panel, PopupAnimation animation)
    {
        panels.Remove(panel);
        panel.IsClickThrough = true;
        panel.View.Stop();
        if (animation == PopupAnimation.None)
        {
            panel.Close();
            return;
        }
        var from = panel.Frame;
        var to = Away(animation, from);
        var alpha = panel.Alpha;
        panel.Animate(0.18, t => t * t, t =>
        {
            panel.SetAlpha(alpha * (1 - t));
            if (animation != PopupAnimation.Fade) panel.Frame = Between(from, to, t);
        }, panel.Close);
    }

    /// <summary>A slide comes from, and leaves to, the named side.</summary>
    private static Native.Rect Away(PopupAnimation animation, Native.Rect f)
    {
        var (dx, dy) = animation switch
        {
            PopupAnimation.Left => (-f.Width, 0), PopupAnimation.Right => (f.Width, 0),
            PopupAnimation.Top => (0, -f.Height), PopupAnimation.Bottom => (0, f.Height), _ => (0, 0),
        };
        return new() { Left = f.Left + dx, Right = f.Right + dx, Top = f.Top + dy, Bottom = f.Bottom + dy };
    }

    private static Native.Rect Between(Native.Rect a, Native.Rect b, double t)
    {
        int Mix(int from, int to) => from + (int)Math.Round((to - from) * t);
        var made = new Native.Rect { Left = Mix(a.Left, b.Left), Top = Mix(a.Top, b.Top) };
        made.Right = made.Left + b.Width;
        made.Bottom = made.Top + b.Height;
        return made;
    }

    private static double EaseOut(double t) => 1 - Math.Pow(1 - t, 3);
    private static double EaseBoth(double t) => t * t * (3 - 2 * t);
}

internal enum PopupAnimation { None, Fade, Left, Right, Top, Bottom }

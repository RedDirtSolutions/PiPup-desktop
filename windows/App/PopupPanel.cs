using Microsoft.UI.Composition;
using Microsoft.UI.Composition.SystemBackdrops;
using Microsoft.UI.Input;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using static PiPupDesktop.Native;

namespace PiPupDesktop;

/// <summary>
/// A window without a frame that floats over everything, on every virtual desktop, and never becomes the active
/// window: typing always stays in the app in use.
///
/// Windows of popups that have gone wait here for the next one. That is quicker, and WinUI sometimes crashes when
/// windows with a see-through background are closed.
/// </summary>
internal sealed class PopupShell
{
    private static readonly nint Black = CreateSolidBrush(0);
    private static readonly Stack<PopupShell> Idle = [];

    private readonly Window window = new() { Title = "PiPup-desktop popup" };
    private readonly SubclassProc proc;  // kept here, because Windows holds a pointer to it
    /// <summary>With a background, or only text and buttons would notice the pointer.</summary>
    private readonly Grid content = new() { Background = new SolidColorBrush(Microsoft.UI.Colors.Transparent) };

    public nint Handle { get; }
    public SizedToContent Root { get; } = new();
    public SystemBackdropElement Acrylic { get; } = new() { SystemBackdrop = LiveAcrylic.Shared };
    public PopupPanel? Owner { get; private set; }

    private PopupShell()
    {
        content.Children.Add(Acrylic);
        Root.Children.Add(content);
        Root.SizeWanted += () => Owner?.SizeChanged();
        window.Content = Root;
        window.SystemBackdrop = ClearBackdrop.Shared;
        Handle = WinRT.Interop.WindowNative.GetWindowHandle(window);

        var presenter = (OverlappedPresenter)window.AppWindow.Presenter;
        presenter.SetBorderAndTitleBar(false, false);
        presenter.IsResizable = presenter.IsMaximizable = presenter.IsMinimizable = false;
        presenter.IsAlwaysOnTop = true;
        window.AppWindow.IsShownInSwitchers = false;
        // without a border WinUI still leaves room for one
        SetWindowLong(Handle, GWL_STYLE, (GetWindowLong(Handle, GWL_STYLE) & ~WS_FRAMES) | WS_POPUP);
        SetWindowLong(Handle, GWL_EXSTYLE,
                      (GetWindowLong(Handle, GWL_EXSTYLE) & ~WS_EX_EDGES) | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_LAYERED);
        SetLayeredWindowAttributes(Handle, 0, 255, 2);
        SetWindowPos(Handle, 0, 0, 0, 0, 0, SWP_NOSIZE | SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
        SetAttribute(Handle, DWMWA_BORDER_COLOR, unchecked((int)0xFFFFFFFE));
        SetAttribute(Handle, DWMWA_CORNERS, 1);
        // an empty blur region makes Windows respect the transparency of what is drawn
        var blur = new BlurBehind { Flags = 3, Enable = 1, Region = CreateRectRgn(-2, -2, -1, -1) };
        DwmEnableBlurBehindWindow(Handle, ref blur);
        DeleteObject(blur.Region);
        proc = Receive;
        SetWindowSubclass(Handle, proc, 1, 0);

        Root.AddHandler(UIElement.PointerPressedEvent, new PointerEventHandler((_, e) => Owner?.Pressed(e)), true);
        Root.AddHandler(UIElement.PointerMovedEvent, new PointerEventHandler((_, e) => Owner?.Moved(e)), true);
        Root.AddHandler(UIElement.PointerReleasedEvent, new PointerEventHandler((_, e) => Owner?.Released(e)), true);
        Root.PointerCaptureLost += (_, e) => { if (ReferenceEquals(e.OriginalSource, Root)) Owner?.Drop(); };
        Root.PointerEntered += (_, e) =>
        {
            // a finger must not press a button that was not there yet
            if (Owner is { } owner && e.Pointer.PointerDeviceType == PointerDeviceType.Mouse) owner.View.IsHovered = true;
        };
        Root.PointerExited += async (_, e) =>
        {
            if (Owner is not { } owner) return;
            // a finger that lifts also leaves, so give it time to reach a button
            if (e.Pointer.PointerDeviceType != PointerDeviceType.Mouse) await Task.Delay(3000);
            owner.View.IsHovered = false;
        };
    }

    /// <summary>Invisible until <see cref="PopupPanel.Reveal"/>, so that its content can be laid out first.</summary>
    public static PopupShell For(PopupPanel owner, Func<PopupShell, PopupView> view)
    {
        var shell = Idle.TryPop(out var used) ? used : new();
        shell.Owner = owner;
        shell.content.Children.Add(view(shell));
        SetAttribute(shell.Handle, DWMWA_CLOAK, 1);
        shell.window.AppWindow.Show(false);
        return shell;
    }

    public void Release()
    {
        Owner = null;
        SetAttribute(Handle, DWMWA_CLOAK, 1);
        window.AppWindow.Hide();
        content.Children.RemoveAt(1);
        Idle.Push(this);
    }

    private nint Receive(nint handle, uint message, nint w, nint l, nint id, nint data)
    {
        const uint WM_ERASEBKGND = 0x14, WM_MOUSEACTIVATE = 0x21, WM_DPICHANGED = 0x2E0;
        const nint MA_NOACTIVATE = 3;
        switch (message)
        {
            case WM_ERASEBKGND:
                GetClientRect(handle, out var area);
                FillRect(w, ref area, Black);
                return 1;
            case WM_MOUSEACTIVATE: return MA_NOACTIVATE;
            case WM_DPICHANGED:
                var result = DefSubclassProc(handle, message, w, l);
                // Windows suggests a size of its own
                window.DispatcherQueue.TryEnqueue(() => Owner?.ScaleChanged());
                return result;
            default: return DefSubclassProc(handle, message, w, l);
        }
    }
}

/// <summary>One popup in its window: where it is, how it moves, and dragging it.</summary>
internal sealed class PopupPanel
{
    private const double DragThreshold = 4;

    private readonly PopupShell shell;
    private (Native.Point Pointer, Rect Frame)? grab;
    private ButtonBase? pressed;
    private CancellationTokenSource? motion;
    private bool closed;

    public string Key { get; }
    public nint Handle => shell.Handle;
    public PopupView View { get; }
    public PopupEntry? Entry { get; set; }
    public Countdown? Countdown { get; set; }
    /// <summary>Set once someone has dragged this popup; it then no longer takes part in stacks.</summary>
    public Placement? Placement { get; set; }
    public string? ScreenId { get; set; }
    /// <summary>Where the popup is, or is gliding to.</summary>
    public Rect? Target { get; set; }
    public bool IsDragging { get; private set; }
    public bool IsShown { get; private set; }
    public double Alpha { get; private set; } = 1;

    public event Action? Dropped;
    /// <summary>The content changed size by itself, e.g. because a picture arrived.</summary>
    public event Action? Resized;

    public PopupPanel(string key)
    {
        Key = key;
        PopupView? view = null;
        shell = PopupShell.For(this, s => view = new(s.Acrylic));
        View = view!;
    }

    public void SizeChanged() { if (IsShown && !closed) Resized?.Invoke(); }

    public void ScaleChanged()
    {
        if (IsDragging || closed) return;
        Target = null;
        Resized?.Invoke();
    }

    /// <summary>
    /// Escape leaves popups without a time limit, such as an overlay that stays all day: they would keep the key
    /// from every other app for as long as they are there.
    /// </summary>
    public bool AnswersEscape => Entry is { Props.Indefinite: false } && !IsClickThrough;

    public double RestingAlpha => Math.Clamp(Entry?.Props.Opacity ?? 1, 0, 1);

    public bool IsClickThrough
    {
        get;
        set
        {
            field = value;
            var style = GetWindowLong(Handle, GWL_EXSTYLE);
            SetWindowLong(Handle, GWL_EXSTYLE, value ? style | WS_EX_TRANSPARENT : style & ~WS_EX_TRANSPARENT);
        }
    }

    public bool IsTopmost => (GetWindowLong(Handle, GWL_EXSTYLE) & WS_EX_TOPMOST) != 0;
    /// <summary>Windows keeps tool windows out of its virtual desktops, so they show on all of them.</summary>
    public bool IsOnEveryDesktop => (GetWindowLong(Handle, GWL_EXSTYLE) & WS_EX_TOOLWINDOW) != 0;

    /// <summary>What the content wants, up to date with the latest changes.</summary>
    public Size2 ContentSize
    {
        get
        {
            shell.Root.UpdateLayout();
            return shell.Root.Wanted;
        }
    }

    public Rect Frame
    {
        get
        {
            GetWindowRect(Handle, out var rect);
            return rect;
        }
        set => SetWindowPos(Handle, 0, value.Left, value.Top, value.Width, value.Height, SWP_NOZORDER | SWP_NOACTIVATE);
    }

    public void SetAlpha(double alpha)
    {
        Alpha = alpha;
        SetLayeredWindowAttributes(Handle, 0, (byte)Math.Round(alpha * 255), 2);
    }

    /// <summary>In front of the other popups, without activating the app or taking the keyboard.</summary>
    public void Reveal()
    {
        const nint topmost = -1;
        SetWindowPos(Handle, topmost, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        SetAttribute(Handle, DWMWA_CLOAK, 0);
        IsShown = true;
    }

    public async void Close()
    {
        if (closed) return;
        closed = true;
        motion?.Cancel();
        SetAttribute(Handle, DWMWA_CLOAK, 1);
        if (View.Media is { } media) await media.Finished;
        shell.Release();
    }

    /// <summary>Calls <paramref name="step"/> with 0 to 1 on every frame. A newer motion takes over from this one.</summary>
    public void Animate(double seconds, Func<double, double> ease, Action<double> step, Action? done = null)
    {
        motion?.Cancel();
        var stop = (motion = new()).Token;
        var start = System.Diagnostics.Stopwatch.GetTimestamp();
        void Next(object? sender, object e)
        {
            var t = stop.IsCancellationRequested ? 1 : Math.Min(1, System.Diagnostics.Stopwatch.GetElapsedTime(start).TotalSeconds / seconds);
            if (!stop.IsCancellationRequested) step(ease(t));
            if (t < 1) return;
            CompositionTarget.Rendering -= Next;
            if (!stop.IsCancellationRequested) done?.Invoke();
        }
        CompositionTarget.Rendering += Next;
    }

    public void StopMoving() => motion?.Cancel();

    // Dragging works from anywhere on the popup, buttons and video included.

    public void Pressed(PointerRoutedEventArgs e)
    {
        if (e.Pointer.PointerDeviceType == PointerDeviceType.Mouse && !e.GetCurrentPoint(shell.Root).Properties.IsLeftButtonPressed) return;
        grab = (Position(e), Frame);
        pressed = null;
        for (var part = e.OriginalSource as DependencyObject; part is not null && pressed is null; part = VisualTreeHelper.GetParent(part))
            pressed = part as ButtonBase;
        // a button holds on to the pointer itself
        if (!e.Handled) shell.Root.CapturePointer(e.Pointer);
    }

    public void Moved(PointerRoutedEventArgs e)
    {
        if (grab is not { } from || !e.Pointer.IsInContact) return;
        var now = Position(e);
        int dx = now.X - from.Pointer.X, dy = now.Y - from.Pointer.Y;
        if (!IsDragging)
        {
            if (Math.Sqrt(dx * dx + dy * dy) <= DragThreshold * shell.Root.XamlRoot.RasterizationScale) return;
            IsDragging = true;
            motion?.Cancel();
            // a button that loses the pointer does not count the press as a click
            pressed?.ReleasePointerCaptures();
            shell.Root.CapturePointer(e.Pointer);
        }
        SetWindowPos(Handle, 0, from.Frame.Left + dx, from.Frame.Top + dy, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    }

    public void Released(PointerRoutedEventArgs e)
    {
        grab = null;
        if (e.Pointer.PointerDeviceType != PointerDeviceType.Mouse) View.IsHovered = true;
        if (IsDragging) shell.Root.ReleasePointerCapture(e.Pointer);
        Drop();
    }

    public void Drop()
    {
        if (!IsDragging) return;
        grab = null;
        IsDragging = false;
        Target = null;
        Dropped?.Invoke();
    }

    /// <summary>On the screen, because the window moves along with the pointer.</summary>
    private Native.Point Position(PointerRoutedEventArgs e)
    {
        if (e.Pointer.PointerDeviceType == PointerDeviceType.Mouse && GetCursorPos(out var mouse)) return mouse;
        // a finger does not move the mouse pointer
        var at = e.GetCurrentPoint(null).Position;
        var scale = shell.Root.XamlRoot.RasterizationScale;
        var frame = Frame;
        return new() { X = frame.Left + (int)Math.Round(at.X * scale), Y = frame.Top + (int)Math.Round(at.Y * scale) };
    }
}

/// <summary>Gives its child all the room it wants, whatever the size of the window is at the moment.</summary>
internal sealed partial class SizedToContent : Panel
{
    public Size2 Wanted { get; private set; }
    public event Action? SizeWanted;

    protected override global::Windows.Foundation.Size MeasureOverride(global::Windows.Foundation.Size available)
    {
        var child = Children[0];
        child.Measure(new(double.PositiveInfinity, double.PositiveInfinity));
        var wanted = new Size2(Math.Ceiling(child.DesiredSize.Width), Math.Ceiling(child.DesiredSize.Height));
        if (wanted != Wanted)
        {
            Wanted = wanted;
            DispatcherQueue.TryEnqueue(() => SizeWanted?.Invoke());
        }
        return new(0, 0);
    }

    protected override global::Windows.Foundation.Size ArrangeOverride(global::Windows.Foundation.Size final)
    {
        Children[0].Arrange(new(0, 0, Wanted.Width, Wanted.Height));
        return final;
    }
}

/// <summary>
/// Whatever the window does not paint shows what is behind it.
///
/// This and <see cref="LiveAcrylic"/> are shared by all popups.
/// </summary>
internal sealed partial class ClearBackdrop : SystemBackdrop
{
    public static readonly ClearBackdrop Shared = new();
    private readonly global::Windows.UI.Composition.CompositionColorBrush clear;

    private ClearBackdrop()
    {
        // the system's compositor needs a queue of its own kind on this thread
        CreateDispatcherQueueController(new() { Size = 12, Thread = 2 }, out _);
        clear = new global::Windows.UI.Composition.Compositor().CreateColorBrush(global::Windows.UI.Color.FromArgb(0, 255, 255, 255));
    }

    protected override void OnTargetConnected(ICompositionSupportsSystemBackdrop target, XamlRoot root)
    {
        base.OnTargetConnected(target, root);
        target.SystemBackdrop = clear;
    }

    // popup windows are never closed, so this only comes when the app ends, and by then touching the target crashes
    protected override void OnTargetDisconnected(ICompositionSupportsSystemBackdrop target) { }

    protected override void OnDefaultSystemBackdropConfigurationChanged(ICompositionSupportsSystemBackdrop target, XamlRoot root) { }
}

/// <summary>Acrylic that stays translucent although its window is never the active one.</summary>
internal sealed partial class LiveAcrylic : SystemBackdrop
{
    public static readonly LiveAcrylic Shared = new();
    private readonly SystemBackdropConfiguration configuration = new() { IsInputActive = true };
    private readonly DesktopAcrylicController controller = new();

    private LiveAcrylic() => controller.SetSystemBackdropConfiguration(configuration);

    protected override void OnTargetConnected(ICompositionSupportsSystemBackdrop target, XamlRoot root)
    {
        base.OnTargetConnected(target, root);
        Follow(target, root);
        controller.AddSystemBackdropTarget(target);
    }

    protected override void OnTargetDisconnected(ICompositionSupportsSystemBackdrop target)
    {
        if (App.IsEnding) return;
        base.OnTargetDisconnected(target);
        controller.RemoveSystemBackdropTarget(target);
    }

    protected override void OnDefaultSystemBackdropConfigurationChanged(ICompositionSupportsSystemBackdrop target, XamlRoot root) => Follow(target, root);

    private void Follow(ICompositionSupportsSystemBackdrop target, XamlRoot root)
    {
        var system = GetDefaultSystemBackdropConfiguration(target, root);
        configuration.Theme = system.Theme;
        configuration.IsHighContrast = system.IsHighContrast;
    }
}

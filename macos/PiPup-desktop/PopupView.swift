import PiPupDesktopKit
import SwiftUI

/// The content of one popup. Dimensions arrive in 1080p pixels and are multiplied by `scale`.
struct PopupView: View {
    let props: PopupProps
    let scale: Double
    let look: Preferences.Look
    let hover: HoverState
    let media: MediaModel?
    let clock: ClockModel
    let countdown: Countdown?
    /// The most space there is on the screen, in points.
    let room: CGSize
    let close: () -> Void
    let press: (PopupProps.Button) -> Void

    private var style: PopupStyle { PopupStyle(props, look: look) }

    var body: some View {
        PopupWidth(range: widthRange) {
            VStack(alignment: .leading, spacing: 0) {
                if fullBleed, let media { mediaView(media) }
                if !fullBleed || hasHeader || !props.buttons.isEmpty || countdown != nil {
                    content
                        .padding(.horizontal, pad)
                        .padding(.vertical, fullBleed ? pad * 2 / 3 : pad)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .modifier(PopupBackground(style: style, scale: scale))
        .overlay(alignment: .topTrailing) { if hover.isInside { controls } }
        .environment(\.colorScheme, style.isDark ? .dark : .light)
        // popups never become the active window, which would dim their buttons
        .environment(\.appearsActive, true)
    }

    private var content: some View {
        VStack(alignment: .leading, spacing: 10 * scale) {
            if !fullBleed, let media { mediaView(media) }
            if hasHeader {
                HStack(spacing: 12 * scale) {
                    if hasIcon && !props.iconOnRight { icon }
                    texts
                    if hasIcon && props.iconOnRight { icon }
                    if props.buttonsInline { buttonRow(props.buttons) }
                }
            }
            if !props.buttonsInline && !props.buttons.isEmpty {
                VStack(alignment: .leading, spacing: 8 * scale) {
                    ForEach(buttonRows, id: \.first!.id) { buttonRow($0) }
                }
            }
            if let countdown {
                CountdownBar(countdown: countdown, color: style.titleColor).frame(height: max(3, 5 * scale))
            }
        }
    }

    private var texts: some View {
        VStack(alignment: .leading, spacing: 2) {
            if let title = props.title, !title.isEmpty {
                Text(clock.fill(title)).font(.system(size: textSize(props.titleSize), weight: .semibold).monospacedDigit(title.contains(PopupClock.placeholder)))
                    .foregroundStyle(style.titleColor)
            }
            if let message = props.message, !message.isEmpty {
                Text(clock.fill(message)).font(.system(size: textSize(props.messageSize)).monospacedDigit(message.contains(PopupClock.placeholder)))
                    .foregroundStyle(style.messageColor)
            }
        }
        .fixedSize(horizontal: false, vertical: true)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var pad: Double { max(0, props.padding ?? 20) * scale }
    private var fullBleed: Bool { props.mediaFullBleed && media != nil }
    private var hasHeader: Bool { hasText || hasIcon || (props.buttonsInline && !props.buttons.isEmpty) }

    private func mediaView(_ media: MediaModel) -> some View {
        MediaView(model: media, props: props, size: mediaSize(media), scale: scale)
            .clipShape(.rect(cornerRadius: fullBleed || props.coversScreen ? 0 : max(0, style.cornerRadius * scale - pad)))
            .frame(maxWidth: .infinity)
    }

    /// In points, small enough to leave room for the padding and the text.
    private func mediaSize(_ media: MediaModel) -> CGSize {
        let inset = fullBleed ? 0 : 2 * pad
        let text = hasHeader || !props.buttons.isEmpty ? 60 * scale : 0
        let box = media.box(room: CGSize(width: max(1, room.width - inset) / scale,
                                         height: max(1, room.height - inset - text) / scale))
        return CGSize(width: (box.width * scale).rounded(), height: (box.height * scale).rounded())
    }

    private var hasIcon: Bool { props.icon?.isEmpty == false }

    private var icon: some View {
        AsyncImage(url: props.icon.flatMap(URL.init(string:))) { $0.resizable().scaledToFit() } placeholder: { Color.clear }
            .frame(width: props.iconWidth * scale)
            .frame(maxHeight: props.iconWidth * scale)
            .accessibilityHidden(true)
    }

    /// At most three to a row, spread evenly: 4 is 2 + 2, 5 is 3 + 2.
    private var buttonRows: [[PopupProps.Button]] {
        let buttons = props.buttons, rows = (buttons.count + 2) / 3
        var start = 0
        return (0..<rows).map { row in
            let count = buttons.count / rows + (row < buttons.count % rows ? 1 : 0)
            defer { start += count }
            return Array(buttons[start..<start + count])
        }
    }

    private func buttonRow(_ buttons: [PopupProps.Button]) -> some View {
        HStack(spacing: 8 * scale) {
            ForEach(buttons, id: \.id) { button in
                Button(button.label) { press(button) }.modifier(PopupButtonLook(props: props, look: look, scale: scale))
            }
        }
        .fixedSize()
    }

    private var hasText: Bool { props.title?.isEmpty == false || props.message?.isEmpty == false }

    /// Text shrinks with the layout but stays readable at desk distance.
    private func textSize(_ size: Double) -> Double { max(11, size * scale) }

    /// A width from the sender is exact. Otherwise text-only popups wrap at a comfortable
    /// line length, and text beside media wraps to the media's width.
    private var widthRange: ClosedRange<Double> {
        if let width = props.width, width > 0 {
            let exact = min(min(max(width, 120), 3840) * scale, room.width)
            return exact...exact
        }
        let wanted = media.map { mediaSize($0).width + (fullBleed ? 0 : 2 * pad) } ?? 640 * scale
        let most = min(max(wanted, 240 * scale), room.width)
        return min(240 * scale, most)...most
    }

    /// Shown under the pointer.
    private var controls: some View {
        HStack(spacing: 6) {
            if let media, media.hasSound {
                control(media.isMuted ? "speaker.slash.fill" : "speaker.wave.2.fill", media.isMuted ? "Unmute" : "Mute",
                        action: media.toggleMute)
            }
            control("xmark", "Close", action: close)
        }
        .padding(6)
    }

    private func control(_ symbol: String, _ label: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: symbol).font(.system(size: 9, weight: .bold)).frame(width: 20, height: 20)
                .background(.regularMaterial, in: .circle)
                .contentShape(.circle)
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
    }
}

/// System buttons, unless the sender styles them or the classic look is chosen.
private struct PopupButtonLook: ViewModifier {
    let props: PopupProps
    let look: Preferences.Look
    let scale: Double

    func body(content: Content) -> some View {
        let styled = props.buttonColor != nil || props.buttonFocusColor != nil || props.buttonTextColor != nil
            || props.buttonBorderColor != nil || props.buttonCornerRadius != nil
        let font = props.buttonSize.map { Font.system(size: max(11, $0 * scale)) }
        if styled || look == .classic {
            content.buttonStyle(PaintedButtonStyle(props: props, scale: scale))
        } else if #available(macOS 26, *) {
            content.buttonStyle(.glass).font(font)
        } else {
            content.buttonStyle(.bordered).font(font)
        }
    }
}

/// The TV app's button, with its focus colour shown under the pointer.
private struct PaintedButtonStyle: ButtonStyle {
    let props: PopupProps
    let scale: Double
    @State private var hovering = false

    func makeBody(configuration: Configuration) -> some View {
        let size = props.buttonSize ?? 14
        let shape = RoundedRectangle(cornerRadius: max(0, props.buttonCornerRadius ?? 12) * scale, style: .continuous)
        let active = hovering || configuration.isPressed
        let fill = active ? Color(pipup: props.buttonFocusColor) ?? Color(pipup: "#2979FF")
            : Color(pipup: props.buttonColor) ?? Color(pipup: "#33FFFFFF")
        configuration.label
            .font(.system(size: max(11, size * scale)))
            .foregroundStyle(Color(pipup: props.buttonTextColor) ?? .white)
            .padding(.horizontal, max(8, size / 14 * 24 * scale))
            .padding(.vertical, max(4, size / 14 * 10 * scale))
            .background(fill ?? .clear, in: shape)
            .overlay { shape.strokeBorder(Color(pipup: props.buttonBorderColor) ?? .white.opacity(active ? 1 : 0.4)) }
            .contentShape(shape)
            .onHover { hovering = $0 }
    }
}

/// As wide as the content wants to be, within `range`; content that wants more wraps.
private struct PopupWidth: Layout {
    let range: ClosedRange<Double>

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        guard let content = subviews.first else { return .zero }
        let ideal = content.sizeThatFits(.unspecified).width.rounded(.up)
        let width = min(max(ideal, range.lowerBound), range.upperBound)
        let height = content.sizeThatFits(ProposedViewSize(width: width, height: nil)).height
        return CGSize(width: width, height: height.rounded(.up))
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        subviews.first?.place(at: bounds.origin, proposal: ProposedViewSize(bounds.size))
    }
}

/// What the sender asked for, with the chosen look filling the gaps.
@MainActor
struct PopupStyle {
    let background: Color?
    let titleColor: Color
    let messageColor: Color
    let borderColor: Color
    let borderWidth: Double
    let cornerRadius: Double
    let isDark: Bool

    init(_ props: PopupProps, look: Preferences.Look) {
        let presets: [String: (Double, String)] = [
            "info": (4, "#2196F3"), "warning": (6, "#FF9800"), "critical": (8, "#F44336"),
        ]
        let preset = presets[props.urgency?.lowercased() ?? ""]
        borderWidth = max(0, props.borderWidth ?? preset?.0 ?? (props.borderColor == nil ? 0 : 4))
        borderColor = Color(pipup: props.borderColor) ?? Color(pipup: preset?.1) ?? .white

        let classic = look == .classic
        background = Color(pipup: props.backgroundColor) ?? (classic ? Color(pipup: "#CC000000") : nil)
        cornerRadius = max(0, props.cornerRadius ?? (classic ? (borderWidth > 0 ? 8 : 0) : 18))
        // The system material follows light and dark mode, so its text must as well. A
        // painted background keeps the white text its sender designed for.
        let painted = background != nil
        titleColor = Color(pipup: props.titleColor) ?? (painted ? .white : .primary)
        messageColor = Color(pipup: props.messageColor) ?? (painted ? .white : .primary.opacity(0.85))
        let systemIsDark = NSApp.effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
        isDark = painted || systemIsDark
    }
}

private struct PopupBackground: ViewModifier {
    let style: PopupStyle
    let scale: Double

    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: style.cornerRadius * scale, style: .continuous)
        Group {
            if let color = style.background {
                content.background(color, in: shape)
            } else if #available(macOS 26, *) {
                content.glassEffect(.regular, in: shape)
            } else {
                content.background(.regularMaterial, in: shape)
            }
        }
        .overlay {
            if style.borderWidth > 0 {
                shape.strokeBorder(style.borderColor, lineWidth: max(1, style.borderWidth * scale))
            }
        }
        .clipShape(shape)
    }
}

private extension Font {
    /// Keeps a counting clock from shifting the text beside it.
    func monospacedDigit(_ on: Bool) -> Font { on ? monospacedDigit() : self }
}

extension Color {
    /// `#RRGGBB` or Android's `#AARRGGBB`. nil for anything else, so a typo falls back
    /// to the default instead of losing the popup.
    init?(pipup text: String?) {
        guard let text, text.hasPrefix("#"), [7, 9].contains(text.count),
              let value = UInt32(text.dropFirst(), radix: 16) else { return nil }
        let alpha = text.count == 9 ? Double(value >> 24) / 255 : 1
        self.init(.sRGB, red: Double(value >> 16 & 0xFF) / 255, green: Double(value >> 8 & 0xFF) / 255,
                  blue: Double(value & 0xFF) / 255, opacity: alpha)
    }
}

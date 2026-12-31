import AppKit
import PiPupDesktopKit
import SwiftUI

/// The picture area: stream, poster until the first frame, live badge, and what went wrong.
struct MediaView: View {
    let model: MediaModel
    let props: PopupProps
    let size: CGSize
    let scale: Double

    var body: some View {
        ZStack {
            if !(props.media?.stream?.transparent ?? false) { Color.black }
            if let picture = model.picture { ImageBox(loaded: picture, mode: .fit) }
            if let engine = model.engine { EngineView(engine: engine) }
            if let poster = model.poster, !model.isPlaying {
                ImageBox(loaded: poster, mode: PosterMode(rawValue: props.media?.stream?.posterMode ?? "") ?? .stretch)
                    .transition(.opacity)
            }
            if !model.isPlaying && model.picture == nil { status }
            if props.liveBadge && model.isPlaying { badge }
        }
        .frame(width: size.width, height: size.height)
        .clipped()
        .animation(.easeOut(duration: 0.15), value: model.isPlaying)
    }

    @ViewBuilder private var status: some View {
        if let problem = model.problem {
            Label("No picture", systemImage: "video.slash.fill")
                .font(.callout).foregroundStyle(.white)
                .padding(.horizontal, 10).padding(.vertical, 5)
                .background(.black.opacity(0.6), in: .capsule)
                .help(problem)
                .accessibilityHint(problem)
        } else if model.poster == nil && model.engine != nil {
            ProgressView().controlSize(.small).colorScheme(.dark)
        }
    }

    private var badge: some View {
        let alignment: Alignment = switch props.liveBadgePosition {
        case "top_left": .topLeading
        case "top_right": .topTrailing
        case "bottom_left": .bottomLeading
        default: .bottomTrailing
        }
        return Text("Live")
            .font(.system(size: max(10, 14 * scale), weight: .bold)).foregroundStyle(.white)
            .padding(.horizontal, 9 * scale).padding(.vertical, 3 * scale)
            .background(Color(pipup: props.liveBadgeColor) ?? Color(pipup: "#FFA500")!, in: .capsule)
            .padding(12 * scale)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: alignment)
    }
}

enum PosterMode: String { case fit, fill, stretch, center }

private struct ImageBox: View {
    let loaded: LoadedImage
    let mode: PosterMode

    var body: some View {
        if loaded.isAnimated {
            AnimatedImage(image: loaded.image)
        } else {
            let image = Image(nsImage: loaded.image)
            switch mode {
            case .fit: image.resizable().scaledToFit()
            case .fill: Color.clear.overlay { image.resizable().scaledToFill() }.clipped()
            case .stretch: image.resizable()
            case .center: Color.clear.overlay { image }.clipped()
            }
        }
    }
}

private struct AnimatedImage: NSViewRepresentable {
    let image: NSImage

    func makeNSView(context: Context) -> NSImageView {
        let view = NSImageView()
        view.animates = true
        view.imageScaling = .scaleProportionallyUpOrDown
        for axis in [NSLayoutConstraint.Orientation.horizontal, .vertical] {
            view.setContentCompressionResistancePriority(.defaultLow, for: axis)
        }
        return view
    }

    func updateNSView(_ view: NSImageView, context: Context) { view.image = image }
}

/// Hosts an engine's own view. The engine outlives this wrapper, so redrawing a popup does
/// not interrupt its stream.
private struct EngineView: NSViewRepresentable {
    let engine: any MediaEngine

    func makeNSView(context: Context) -> Container { Container() }
    func updateNSView(_ container: Container, context: Context) { container.show(engine) }

    final class Container: NSView {
        private var isInteractive = false

        func show(_ engine: any MediaEngine) {
            isInteractive = engine.isInteractive
            guard engine.view.superview !== self else { return }
            subviews.forEach { $0.removeFromSuperview() }
            engine.view.frame = bounds
            engine.view.autoresizingMask = [.width, .height]
            addSubview(engine.view)
        }

        override func hitTest(_ point: NSPoint) -> NSView? { isInteractive ? super.hitTest(point) : nil }
    }
}

import CoreGraphics

/// Where popups go on a screen. Pure arithmetic in AppKit coordinates (y grows upwards).
public enum PopupLayout {
    /// Gap to the screen edge and between stacked popups, in the sender's pixels.
    public static let margin = 20.0
    public static let gap = 12.0

    /// Senders lay popups out for a 1080p TV. Shrink that canvas to fit, never enlarge it.
    public static func scale(for area: CGSize) -> Double { min(1, area.width / 1920, area.height / 1080) }

    public struct Item: Sendable {
        public var key: String
        public var size: CGSize
        public var position: PopupProps.Position
        public var axis: PopupProps.StackAxis?

        public init(key: String, size: CGSize, position: PopupProps.Position, axis: PopupProps.StackAxis?) {
            self.key = key
            self.size = size
            self.position = position
            self.axis = axis
        }
    }

    /// Frames for `items`, oldest first. Popups without an axis sit at their position and may
    /// overlap; the others line up away from the edge. A stack that reaches the far side of
    /// the screen continues in a new row or column, so nothing ends up out of sight.
    public static func arrange(_ items: [Item], in area: CGRect, scale: Double) -> [String: CGRect] {
        struct Stack: Hashable {
            var position: PopupProps.Position
            var axis: PopupProps.StackAxis
        }
        let margin = margin * scale, gap = gap * scale
        var frames: [String: CGRect] = [:]
        var stacks: [Stack: [Item]] = [:]
        for item in items {
            if let axis = item.axis {
                stacks[Stack(position: item.position, axis: axis), default: []].append(item)
            } else {
                frames[item.key] = place(item.size, at: item.position, in: area, margin: margin)
            }
        }
        for (stack, items) in stacks {
            let vertical = stack.axis == .vertical
            var along = 0.0  // from the first popup to the start of the next
            var across = 0.0  // from the first row or column to the current one
            var thickness = 0.0
            var first: CGRect?
            for item in items {
                var frame = place(item.size, at: item.position, in: area, margin: margin)
                let start = first ?? frame
                func moved(_ along: Double, _ across: Double) -> CGRect {
                    let direction = stack.position.direction
                    var f = frame
                    if vertical {
                        // a centred stack grows from the first popup's top edge
                        if direction.y == 0 { f.origin.y = start.maxY - f.height }
                        f.origin.y += (direction.y == 0 ? -1 : direction.y) * along
                        f.origin.x += (direction.x == 0 ? 1 : direction.x) * across
                    } else {
                        if direction.x == 0 { f.origin.x = start.minX }
                        f.origin.x += (direction.x == 0 ? 1 : direction.x) * along
                        f.origin.y += (direction.y == 0 ? -1 : direction.y) * across
                    }
                    return f
                }
                var candidate = moved(along, across)
                let fits = area.insetBy(dx: -0.5, dy: -0.5)
                let overflows = vertical ? candidate.minY < fits.minY || candidate.maxY > fits.maxY
                    : candidate.minX < fits.minX || candidate.maxX > fits.maxX
                if overflows, along > 0 {
                    across += thickness + gap
                    along = 0
                    thickness = 0
                    candidate = moved(along, across)
                }
                frame = keep(candidate, in: area)
                first = first ?? frame
                frames[item.key] = frame.rounded
                along += (vertical ? item.size.height : item.size.width) + gap
                thickness = max(thickness, vertical ? item.size.width : item.size.height)
            }
        }
        return frames
    }

    static func place(_ size: CGSize, at position: PopupProps.Position, in area: CGRect, margin: Double) -> CGRect {
        let direction = position.direction
        let x = direction.x > 0 ? area.minX + margin
            : direction.x < 0 ? area.maxX - margin - size.width : area.midX - size.width / 2
        let y = direction.y > 0 ? area.minY + margin
            : direction.y < 0 ? area.maxY - margin - size.height : area.midY - size.height / 2
        return CGRect(x: x, y: y, width: size.width, height: size.height).rounded
    }

    /// Moves a frame the least needed to be fully inside; one that is too big keeps its top
    /// left corner in view.
    public static func keep(_ frame: CGRect, in area: CGRect) -> CGRect {
        var f = frame
        f.origin.x = max(area.minX, min(f.minX, area.maxX - f.width))
        f.origin.y = min(area.maxY - f.height, max(f.minY, area.minY))
        return f
    }
}

/// Where someone dragged a popup: a distance from the nearest corner, so it stays put
/// when the popup changes size and still makes sense when the screen does.
public struct Placement: Codable, Equatable, Sendable {
    public var fromRight: Bool
    public var fromTop: Bool
    public var dx: Double
    public var dy: Double
    /// The display it was dropped on.
    public var screen: String

    public init(of frame: CGRect, in area: CGRect, screen: String) {
        fromRight = frame.midX > area.midX
        fromTop = frame.midY > area.midY
        dx = fromRight ? area.maxX - frame.maxX : frame.minX - area.minX
        dy = fromTop ? area.maxY - frame.maxY : frame.minY - area.minY
        self.screen = screen
    }

    public func frame(size: CGSize, in area: CGRect) -> CGRect {
        let x = fromRight ? area.maxX - dx - size.width : area.minX + dx
        let y = fromTop ? area.maxY - dy - size.height : area.minY + dy
        return PopupLayout.keep(CGRect(origin: CGPoint(x: x, y: y), size: size), in: area).rounded
    }
}

extension PopupProps {
    public enum StackAxis: Sendable { case vertical, horizontal }

    /// nil for a popup that keeps its fixed position. The centre never stacks.
    public var stackAxis: StackAxis? {
        guard position != .center, !coversScreen else { return nil }
        return switch stack?.lowercased() {
        case "vertical": .vertical
        case "horizontal": .horizontal
        default: nil
        }
    }
}

extension PopupProps.Position {
    /// The way to the middle of the screen: 1 right/up, -1 left/down, 0 on a centred axis.
    var direction: (x: Double, y: Double) {
        let x = switch self {
        case .topLeft, .bottomLeft, .centerLeft: 1.0
        case .topRight, .bottomRight, .centerRight: -1.0
        case .center, .topCenter, .bottomCenter: 0.0
        }
        let y = switch self {
        case .bottomLeft, .bottomRight, .bottomCenter: 1.0
        case .topLeft, .topRight, .topCenter: -1.0
        case .center, .centerLeft, .centerRight: 0.0
        }
        return (x, y)
    }
}

extension CGRect {
    var rounded: CGRect { CGRect(x: minX.rounded(), y: minY.rounded(), width: width, height: height) }
}

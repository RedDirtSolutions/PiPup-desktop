import CoreGraphics
import Testing
@testable import PiPupDesktopKit

@Suite struct LayoutTests {
    let area = CGRect(x: 0, y: 0, width: 1920, height: 1080)
    typealias Item = PopupLayout.Item

    private func stack(_ position: PopupProps.Position, _ axis: PopupProps.StackAxis, _ sizes: [CGSize],
                       in area: CGRect? = nil, scale: Double = 1) -> [CGRect] {
        let items = sizes.enumerated().map { Item(key: "\($0)", size: $1, position: position, axis: axis) }
        let frames = PopupLayout.arrange(items, in: area ?? self.area, scale: scale)
        return items.map { frames[$0.key]! }
    }

    @Test func fixedPopupsSitAtTheirCornerWithTheTVMargin() {
        let size = CGSize(width: 200, height: 100)
        let expected: [(PopupProps.Position, CGPoint)] = [
            (.topRight, CGPoint(x: 1700, y: 960)), (.topLeft, CGPoint(x: 20, y: 960)),
            (.bottomRight, CGPoint(x: 1700, y: 20)), (.bottomLeft, CGPoint(x: 20, y: 20)),
            (.center, CGPoint(x: 860, y: 490)), (.topCenter, CGPoint(x: 860, y: 960)),
            (.bottomCenter, CGPoint(x: 860, y: 20)), (.centerLeft, CGPoint(x: 20, y: 490)),
            (.centerRight, CGPoint(x: 1700, y: 490)),
        ]
        for (position, origin) in expected {
            let frames = PopupLayout.arrange([Item(key: "a", size: size, position: position, axis: nil)], in: area, scale: 1)
            #expect(frames["a"] == CGRect(origin: origin, size: size), "\(position)")
        }
    }

    @Test func verticalStackGrowsDownFromTheTop() {
        let f = stack(.topRight, .vertical, [CGSize(width: 300, height: 200), CGSize(width: 200, height: 100)])
        #expect(f[0].maxY == 1060 && f[1].maxY == f[0].minY - 12)
        #expect(f[0].maxX == 1900 && f[1].maxX == 1900)
    }

    @Test func horizontalStackGrowsLeftFromTheRight() {
        let f = stack(.bottomRight, .horizontal, [CGSize(width: 282, height: 250), CGSize(width: 282, height: 250)])
        #expect(f[0].maxX == 1900 && f[1].maxX == f[0].minX - 12 && f[1].minY == 20)
    }

    @Test func centredStackKeepsTheFirstPopupCentred() {
        let sizes = [CGSize(width: 200, height: 100), CGSize(width: 200, height: 60)]
        let down = stack(.centerLeft, .vertical, sizes)
        #expect(down[0].midY == 540 && down[1].maxY == down[0].minY - 12)
        let right = stack(.topCenter, .horizontal, sizes)
        #expect(right[0].midX == 960 && right[1].minX == right[0].maxX + 12)
    }

    @Test func sixCameraTilesFitOneRowOnAThirteenInchMac() {
        let screen = CGRect(x: 0, y: 0, width: 1440, height: 870)
        let scale = PopupLayout.scale(for: screen.size)
        #expect(scale == 0.75)
        let tile = CGSize(width: 282 * scale, height: 250 * scale)
        let f = stack(.bottomRight, .horizontal, Array(repeating: tile, count: 6), in: screen, scale: scale)
        #expect(Set(f.map(\.minY)) == [15])
        #expect(f.allSatisfy { screen.contains($0) })
    }

    @Test(arguments: PopupProps.Position.allCases.filter { $0 != .center }, [PopupProps.StackAxis.vertical, .horizontal])
    func longStacksWrapAndNeverOverlapOrLeaveTheScreen(position: PopupProps.Position, axis: PopupProps.StackAxis) {
        let f = stack(position, axis, Array(repeating: CGSize(width: 400, height: 250), count: 6))
        for (i, a) in f.enumerated() {
            #expect(area.contains(a))
            for b in f[(i + 1)...] { #expect(!a.intersects(b), "\(position) \(axis)") }
        }
    }

    @Test func fixedPopupsDoNotPushStacks() {
        let size = CGSize(width: 100, height: 100)
        let f = PopupLayout.arrange([Item(key: "fixed", size: size, position: .topRight, axis: nil),
                                     Item(key: "stacked", size: size, position: .topRight, axis: .vertical)], in: area, scale: 1)
        #expect(f["fixed"] == f["stacked"])
    }

    @Test func centreAndFullScreenNeverStack() throws {
        var p = PopupProps()
        p.stack = "vertical"
        #expect(p.stackAxis == .vertical)
        p.position = .center
        #expect(p.stackAxis == nil)
        p.position = .topLeft
        p.fullscreen = true
        #expect(p.stackAxis == nil)
    }

    @Test func draggedPopupHoldsItsNearestCornerWhenItGrows() {
        let dropped = CGRect(x: 1500, y: 700, width: 300, height: 200)
        let p = Placement(of: dropped, in: area, screen: "s")
        #expect(p.frame(size: dropped.size, in: area) == dropped)
        let grown = p.frame(size: CGSize(width: 500, height: 400), in: area)
        #expect(grown.maxX == dropped.maxX && grown.maxY == dropped.maxY)
    }

    @Test func draggedPopupStaysInViewOnASmallerScreen() {
        let small = CGRect(x: -800, y: 100, width: 800, height: 500)
        let p = Placement(of: CGRect(x: 900, y: 500, width: 300, height: 200), in: area, screen: "s")
        #expect(small.contains(p.frame(size: CGSize(width: 300, height: 200), in: small)))
    }
}

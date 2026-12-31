import Foundation
import Testing
@testable import PiPupDesktopKit

@Suite struct ClockTests {
    let start = ContinuousClock.now
    func report(_ s: Int, running: Bool = true, ahead: Int = 6) -> PopupProps.Clock { .init(seconds: s, running: running, maxAhead: ahead) }

    @Test func countsUntilTheLimit() {
        let c = PopupClock(report(58), now: start)
        #expect(c.text(at: start) == "0:58")
        #expect(c.text(at: start + .seconds(3)) == "1:01")
        #expect(c.nextTick(at: start + .milliseconds(3200)) == start + .seconds(4))
        #expect(c.seconds(at: start + .seconds(60)) == 64)
        #expect(c.nextTick(at: start + .seconds(6)) == nil)
    }

    @Test func pausedStandsStill() {
        let c = PopupClock(report(3725, running: false), now: start)
        #expect(c.text(at: start + .seconds(30)) == "1:02:05")
        #expect(c.nextTick(at: start) == nil)
    }

    @Test func smallDifferencesDoNotJump() {
        var c = PopupClock(report(10), now: start)
        c.update(report(14), now: start + .milliseconds(5100))
        #expect(c.seconds(at: start + .milliseconds(5100)) == 15)
        #expect(c.seconds(at: start + .seconds(60)) == 20)
        c.update(report(100), now: start + .seconds(8))
        #expect(c.seconds(at: start + .seconds(9)) == 101)
        c.update(report(102, running: false), now: start + .seconds(10))
        #expect(c.seconds(at: start + .seconds(20)) == 102)
    }

    @Test func negativeIsZero() { #expect(PopupClock(report(-5, running: false), now: start).text(at: start) == "0:00") }
}

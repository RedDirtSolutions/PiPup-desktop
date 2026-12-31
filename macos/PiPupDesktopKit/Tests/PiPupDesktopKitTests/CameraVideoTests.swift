import CoreMedia
import Foundation
import Testing
@testable import PiPupDesktopKit

@Suite struct CameraVideoTests {
    // 640x480 baseline parameter sets
    let sps = Data([0x67, 0x42, 0xC0, 0x1E, 0xD9, 0x00, 0xA0, 0x3D, 0xA1, 0x00, 0x00, 0x03, 0x00, 0x01, 0x00, 0x00, 0x03, 0x00, 0x32, 0x0F, 0x16, 0x2E, 0x48])
    let pps = Data([0x68, 0xCB, 0x83, 0xCB, 0x20])

    func annexB(_ units: Data..., long: Bool = true) -> Data {
        units.reduce(into: Data()) { $0.append(contentsOf: long ? [0, 0, 0, 1] : [0, 0, 1]); $0.append($1) }
    }

    @Test func splitsUnits() {
        let a = Data([0x65, 0, 0, 3, 1, 9]), b = Data([0x41, 7])
        #expect(CameraVideo.units(in: annexB(a, b)) == [a, b])
        #expect(CameraVideo.units(in: annexB(a, b, long: false)) == [a, b])
        #expect(CameraVideo.units(in: Data([1, 2, 3])).isEmpty && CameraVideo.units(in: Data()).isEmpty)
        #expect(CameraVideo.units(in: Data([9]) + annexB(a) + Data([0, 0])) == [a])
    }

    @Test func buildsFrames() throws {
        var video = CameraVideo(codec: .h264, setup: Data())
        let early = video.frame(from: annexB(Data([0x65, 1, 2])))
        #expect(early == nil, "no parameter sets yet")
        let first = video.frame(from: annexB(sps, pps, Data([0x65, 1, 2])))
        let frame = try #require(first)
        #expect(frame.isKeyframe && frame.data == Data([0, 0, 0, 3, 0x65, 1, 2]))
        let size = CMVideoFormatDescriptionGetDimensions(frame.format)
        #expect(size.width == 640 && size.height == 480)
        let next = video.frame(from: annexB(Data([0x41, 5])))
        #expect(next?.isKeyframe == false)
        var described = CameraVideo(codec: .h264, setup: annexB(sps, pps))
        let fromDescription = described.frame(from: annexB(Data([0x65, 1])))
        #expect(fromDescription != nil)
    }

    @Test func survivesGarbage() {
        var video = CameraVideo(codec: .hevc, setup: Data([0, 0, 1]))
        for _ in 0..<200 { _ = video.frame(from: Data((0..<64).map { _ in UInt8.random(in: 0...3) })) }
        var broken = CameraVideo(codec: .h264, setup: annexB(Data([0x67, 1]), Data([0x68, 1])))
        _ = broken.frame(from: annexB(Data([0x65, 1])))
    }

    @Test func telephoneSound() {
        #expect(G711.decode(Data([0xFF, 0x7F, 0x00, 0x80]), aLaw: false) == [0, 0, -32124, 32124])
        #expect(G711.decode(Data([0xD5, 0x55, 0x2A, 0xAA]), aLaw: true) == [8, -8, -32256, 32256])
    }
}

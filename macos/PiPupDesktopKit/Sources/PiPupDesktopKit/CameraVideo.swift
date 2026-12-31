import CoreMedia
import Foundation

/// Turns the video a camera sends (Annex B: units separated by start codes) into the form
/// macOS decodes (units with their length in front, parameter sets apart).
public struct CameraVideo: Sendable {
    public enum Codec: Sendable { case h264, hevc }

    public struct Frame {
        public var data: Data
        public var isKeyframe: Bool
        public var format: CMVideoFormatDescription
    }

    private let codec: Codec
    /// Latest parameter sets by unit type: SPS and PPS, for HEVC also VPS.
    private var sets: [UInt8: Data] = [:]
    private var format: CMVideoFormatDescription?

    /// `setup` holds the parameter sets from the stream's description, if it had any.
    public init(codec: Codec, setup: Data) {
        self.codec = codec
        for unit in Self.units(in: setup) { remember(unit) }
    }

    /// nil until the parameter sets are known, or when there is no picture in the data.
    public mutating func frame(from data: Data) -> Frame? {
        var picture = Data(capacity: data.count + 16), isKeyframe = false
        for unit in Self.units(in: data) {
            if remember(unit) { continue }
            let type = type(of: unit)
            isKeyframe = isKeyframe || (codec == .h264 ? type == 5 : (16...21).contains(type))
            withUnsafeBytes(of: UInt32(unit.count).bigEndian) { picture.append(contentsOf: $0) }
            picture.append(unit)
        }
        guard !picture.isEmpty, let format = currentFormat() else { return nil }
        return Frame(data: picture, isKeyframe: isKeyframe, format: format)
    }

    /// The units between start codes, without the codes and trailing zeros.
    static func units(in data: Data) -> [Data] {
        var found: [Data] = []
        data.withUnsafeBytes { (bytes: UnsafeRawBufferPointer) in
            let count = bytes.count
            var start: Int?, i = 0
            func close(_ end: Int) {
                guard let start else { return }
                var end = end
                while end > start, bytes[end - 1] == 0 { end -= 1 }
                if end > start { found.append(Data(bytes[start..<end])) }
            }
            while i + 2 < count {
                if bytes[i + 2] > 1 {
                    i += 3
                } else if bytes[i] == 0, bytes[i + 1] == 0, bytes[i + 2] == 1 {
                    close(i)
                    start = i + 3
                    i += 3
                } else {
                    i += 1
                }
            }
            close(count)
        }
        return found
    }

    private func type(of unit: Data) -> UInt8 {
        let first = unit.first ?? 0
        return codec == .h264 ? first & 0x1F : first >> 1 & 0x3F
    }

    private var needed: [UInt8] { codec == .h264 ? [7, 8] : [32, 33, 34] }

    @discardableResult
    private mutating func remember(_ unit: Data) -> Bool {
        let type = type(of: unit)
        guard needed.contains(type) else { return false }
        if sets[type] != unit {
            sets[type] = unit
            format = nil
        }
        return true
    }

    private mutating func currentFormat() -> CMVideoFormatDescription? {
        if let format { return format }
        let units = needed.compactMap { sets[$0] }
        guard units.count == needed.count else { return nil }
        // the C call wants all sets in memory at once
        let joined = units.reduce(into: Data()) { $0.append($1) }, sizes = units.map(\.count)
        joined.withUnsafeBytes { (bytes: UnsafeRawBufferPointer) in
            var offset = 0
            let pointers = sizes.map { size in
                defer { offset += size }
                return bytes.baseAddress!.advanced(by: offset).assumingMemoryBound(to: UInt8.self)
            }
            switch codec {
            case .h264:
                CMVideoFormatDescriptionCreateFromH264ParameterSets(
                    allocator: nil, parameterSetCount: sizes.count, parameterSetPointers: pointers, parameterSetSizes: sizes,
                    nalUnitHeaderLength: 4, formatDescriptionOut: &format)
            case .hevc:
                CMVideoFormatDescriptionCreateFromHEVCParameterSets(
                    allocator: nil, parameterSetCount: sizes.count, parameterSetPointers: pointers, parameterSetSizes: sizes,
                    nalUnitHeaderLength: 4, extensions: nil, formatDescriptionOut: &format)
            }
        }
        return format
    }
}

/// G.711, the telephone sound most cameras send.
public enum G711 {
    public static func decode(_ data: Data, aLaw: Bool) -> [Int16] { data.map { aLaw ? self.aLaw($0) : muLaw($0) } }

    private static func muLaw(_ byte: UInt8) -> Int16 {
        let b = ~byte, magnitude = ((Int(b & 0x0F) << 3) + 0x84) << Int(b >> 4 & 7)
        return Int16(b & 0x80 != 0 ? 0x84 - magnitude : magnitude - 0x84)
    }

    private static func aLaw(_ byte: UInt8) -> Int16 {
        let b = byte ^ 0x55, exponent = Int(b >> 4 & 7)
        var magnitude = Int(b & 0x0F) << 4 + 8
        if exponent > 0 { magnitude = (magnitude + 0x100) << (exponent - 1) }
        return Int16(b & 0x80 != 0 ? magnitude : -magnitude)
    }
}

namespace PiPupDesktop;

/// <summary>What Windows has to be told about the packets a camera sends.</summary>
public static class CameraVideo
{
    /// <summary>Whether a picture can be decoded without the ones before it. Units are separated by start codes (Annex B).</summary>
    public static bool IsKeyframe(ReadOnlySpan<byte> data, bool hevc)
    {
        for (int at; (at = data.IndexOf("\0\0\u0001"u8)) >= 0 && at + 3 < data.Length; data = data[(at + 3)..])
        {
            var type = hevc ? data[at + 3] >> 1 & 0x3F : data[at + 3] & 0x1F;
            if (hevc ? type is >= 16 and <= 21 : type == 5) return true;
        }
        return false;
    }

    /// <summary>
    /// A key frame together with the description of the picture (its parameter sets) from when the connection
    /// opened, unless it brings its own.
    /// </summary>
    public static byte[] WithSetup(byte[] frame, byte[] setup, bool hevc)
    {
        // anything else than start codes would not be understood
        if (!setup.AsSpan().StartsWith("\0\0\u0001"u8) && !setup.AsSpan().StartsWith("\0\0\0\u0001"u8)) return frame;
        for (var i = 0; i + 3 < frame.Length; i++)
            if (frame[i] == 0 && frame[i + 1] == 0 && frame[i + 2] == 1 && (hevc ? frame[i + 3] >> 1 & 0x3F : frame[i + 3] & 0x1F) == (hevc ? 33 : 7)) return frame;
        return [.. setup, .. frame];
    }

    /// <summary>
    /// The header that lets a raw AAC packet stand on its own (ADTS), from the stream's description. Null when it
    /// describes something else.
    /// </summary>
    public static Func<byte[], byte[]>? AacHeader(ReadOnlySpan<byte> setup)
    {
        if (setup.Length < 2) return null;
        int type = setup[0] >> 3, rate = (setup[0] & 7) << 1 | setup[1] >> 7, channels = setup[1] >> 3 & 0xF;
        // type 5 and 29 describe an extension; the packets themselves are plain AAC-LC
        if (rate > 12 || channels is 0 or > 7) return null;
        var profile = type is >= 1 and <= 4 ? type - 1 : 1;
        return packet =>
        {
            var size = packet.Length + 7;
            return [0xFF, 0xF1, (byte)(profile << 6 | rate << 2 | channels >> 2), (byte)((channels & 3) << 6 | size >> 11),
                    (byte)(size >> 3), (byte)((size & 7) << 5 | 0x1F), 0xFC, .. packet];
        };
    }
}

/// <summary>G.711, the telephone sound most cameras send.</summary>
public static class G711
{
    public static short[] Decode(ReadOnlySpan<byte> data, bool aLaw)
    {
        var samples = new short[data.Length];
        for (var i = 0; i < data.Length; i++) samples[i] = aLaw ? ALaw(data[i]) : MuLaw(data[i]);
        return samples;
    }

    private static short MuLaw(byte value)
    {
        int b = (byte)~value, magnitude = (((b & 0x0F) << 3) + 0x84) << (b >> 4 & 7);
        return (short)((b & 0x80) != 0 ? 0x84 - magnitude : magnitude - 0x84);
    }

    private static short ALaw(byte value)
    {
        int b = value ^ 0x55, exponent = b >> 4 & 7, magnitude = ((b & 0x0F) << 4) + 8;
        if (exponent > 0) magnitude = (magnitude + 0x100) << (exponent - 1);
        return (short)((b & 0x80) != 0 ? magnitude : -magnitude);
    }
}

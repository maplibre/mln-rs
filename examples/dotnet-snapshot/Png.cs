using System.Buffers.Binary;
using System.IO.Compression;

using MapLibre.Native;

namespace MapLibre.Examples.Snapshot;

/// <summary>Writes an image as a PNG, which needs nothing but the base library.</summary>
internal static class Png
{
    private static readonly byte[] Signature = [0x89, (byte)'P', (byte)'N', (byte)'G', 0x0D, 0x0A, 0x1A, 0x0A];
    private static readonly uint[] CrcTable = MakeCrcTable();

    /// <summary>Writes <paramref name="image"/> to <paramref name="output"/> as 8-bit RGBA, which PNG keeps straight.</summary>
    public static void Write(Stream output, PremultipliedRgba8Image image)
    {
        output.Write(Signature);
        var header = new byte[13];
        BinaryPrimitives.WriteUInt32BigEndian(header, image.Width);
        BinaryPrimitives.WriteUInt32BigEndian(header.AsSpan(4), image.Height);
        header[8] = 8; // bits per channel
        header[9] = 6; // RGBA
        WriteChunk(output, "IHDR", header);
        WriteChunk(output, "IDAT", Compress(image));
        WriteChunk(output, "IEND", []);
    }

    // Each row starts with its filter, none, and its pixels lose their premultiplied alpha.
    private static byte[] Compress(PremultipliedRgba8Image image)
    {
        using var compressed = new MemoryStream();
        using (var zlib = new ZLibStream(compressed, CompressionLevel.Optimal, leaveOpen: true))
        {
            ReadOnlySpan<byte> pixels = image.Pixels.Span;
            var row = new byte[1 + (image.Width * 4)];
            for (int y = 0; y < image.Height; y++)
            {
                ReadOnlySpan<byte> source = pixels.Slice((int)(y * image.Stride), (int)(image.Width * 4));
                for (int x = 0; x < source.Length; x += 4)
                {
                    byte alpha = source[x + 3];
                    for (int channel = 0; channel < 3; channel++)
                    {
                        row[1 + x + channel] = alpha == 0 ? (byte)0 : (byte)Math.Min(255, source[x + channel] * 255 / alpha);
                    }

                    row[1 + x + 3] = alpha;
                }

                zlib.Write(row);
            }
        }

        return compressed.ToArray();
    }

    private static void WriteChunk(Stream output, string type, ReadOnlySpan<byte> data)
    {
        Span<byte> field = stackalloc byte[4];
        BinaryPrimitives.WriteUInt32BigEndian(field, (uint)data.Length);
        output.Write(field);
        Span<byte> typeBytes = stackalloc byte[4];
        for (int i = 0; i < 4; i++)
        {
            typeBytes[i] = (byte)type[i];
        }

        output.Write(typeBytes);
        output.Write(data);
        BinaryPrimitives.WriteUInt32BigEndian(field, ~Crc(Crc(uint.MaxValue, typeBytes), data));
        output.Write(field);
    }

    private static uint Crc(uint crc, ReadOnlySpan<byte> data)
    {
        foreach (byte value in data)
        {
            crc = CrcTable[(crc ^ value) & 0xFF] ^ (crc >> 8);
        }

        return crc;
    }

    private static uint[] MakeCrcTable()
    {
        var table = new uint[256];
        for (uint n = 0; n < 256; n++)
        {
            uint c = n;
            for (int k = 0; k < 8; k++)
            {
                c = (c & 1) != 0 ? 0xEDB88320 ^ (c >> 1) : c >> 1;
            }

            table[n] = c;
        }

        return table;
    }
}

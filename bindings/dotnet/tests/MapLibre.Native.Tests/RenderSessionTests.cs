using static MapLibre.Native.Tests.Support;

namespace MapLibre.Native.Tests;

/// <summary>A render session attaches to a map, renders its frames, and reads them back.</summary>
public sealed class RenderSessionTests
{
    private static readonly GpuSync Finished = new(GpuSyncKind.CpuComplete, 0, 0);

    private static RenderSessionAttachOptions CoreWorker(Signal? frames = null) => new()
    {
        Driver = RenderDriverKind.CoreWorker,
        ProducerSyncKinds = GpuSyncKinds.None,
        FrameWake = frames,
        KeepDepth = false,
    };

    private static RenderTarget.Offscreen Offscreen(uint width, uint height) =>
        new RenderTarget.Offscreen(new OffscreenTarget(new LogicalSize(width, height)));

    [Fact]
    public async Task A_map_renders_offscreen_and_reads_back()
    {
        await using var runtime = new Runtime();
        await using Map map = await runtime.CreateMapAsync(MapMode.Static);
        await map.SetStyleJsonAsync(WestBlue, Token).Within();
        PremultipliedRgba8Image image;
        await using (RenderSession session = await map.AttachAsync(Offscreen(64, 32), null, CoreWorker(), Token))
        {
            // The image waits for the GeoJSON source's tiles, which the library's threads make.
            await map.RequestStillImageAsync(Token).Within();
            image = await session.ReadTextureAsync(Token).Within();
        }

        Assert.Equal((64U, 32U), (image.Width, image.Height));
        Assert.Equal([0, 0, 255, 255], Pixel(image, 16, 16));
        Assert.Equal([255, 0, 0, 255], Pixel(image, 48, 16));
    }

    [Fact]
    public async Task An_offscreen_session_renders_a_frame_that_reads_back()
    {
        await using var runtime = new Runtime();
        using var frames = new Signal();
        await using Map map = await runtime.CreateMapAsync(MapMode.Continuous);
        await map.SetStyleJsonAsync(Red, Token).Within();
        RenderSession session = await map.AttachAsync(Offscreen(64, 32), null, CoreWorker(frames), Token);
        await using (session)
        {
            IReadOnlyList<RenderFrameResult> results = await RenderAsync(session, frames, 7);
            Assert.Equal([(7UL, RenderResult.Rendered)], results.Select(result => (result.Token, result.Disposition)));
            PremultipliedRgba8Image image = await session.ReadTextureAsync(Token).Within();
            Assert.Equal((64U, 32U), (image.Width, image.Height));
            Assert.Equal([255, 0, 0, 255], Pixel(image, 0, 0));
            await session.ReleaseAsync(Token).Within();
        }
    }

    [Fact]
    public async Task An_offscreen_session_has_no_frames_to_acquire()
    {
        await using var runtime = new Runtime();
        await using Map map = await runtime.CreateMapAsync(MapMode.Continuous, 16, 16);
        await using RenderSession session = await map.AttachAsync(Offscreen(16, 16), null, CoreWorker(), Token);
        Assert.Throws<UnsupportedException>(session.AcquireFrame);
    }

    [Fact]
    public async Task An_exported_ring_lends_its_frames_until_a_release_or_discard()
    {
        // Without a device, the session renders on the first of the platform's backends whose
        // device exports one of the kinds: IOSurfaces on Apple's platforms, and Vulkan memory
        // elsewhere.
        var target = new RenderTarget.ExportedRing(
            new ExportedRingTarget(new LogicalSize(64, 32), 3, GpuExportKinds.IoSurface | GpuExportKinds.OpaqueFd, [], 0));
        await using var runtime = new Runtime();
        using var frames = new Signal();
        await using Map map = await runtime.CreateMapAsync(MapMode.Continuous);
        await map.SetStyleJsonAsync(Red, Token).Within();
        RenderSession session;
        try
        {
            session = await map.AttachAsync(target, null, CoreWorker(frames), Token);
        }
        catch (UnsupportedException)
        {
            Assert.Skip("No device here exports an IOSurface or opaque memory.");
            return;
        }

        await using (session)
        {
            // Without producer sync kinds, a frame finishes before it's acquired.
            using AcquiredFrame first = await RenderAndAcquireAsync(session, frames, 1);
            Assert.Equal(1UL, first.GetResult().Token);
            Assert.Equal(GpuSyncKind.CpuComplete, first.GetProducerSync().Kind);
            (uint width, uint height, double scaleFactor) = TextureSize(session, first);
            PhysicalSize size = RenderTarget.ComputePhysicalSize(new LogicalExtent(64, 32, scaleFactor));
            Assert.Equal((size.Width, size.Height), (width, height));
            // A view holds the frame, so a release fails and leaves it to release again once the
            // view ends.
            using (first.ViewBegin())
            {
                Assert.Throws<BusyException>(() => first.Release(Finished));
            }

            first.Release(Finished);
            Assert.Throws<InvalidStateException>(() => first.GetResult());

            // A discard ends the frame even while a view of it is open.
            using AcquiredFrame second = await RenderAndAcquireAsync(session, frames, 2);
            using (second.ViewBegin())
            {
                second.Discard();
                Assert.Throws<InvalidStateException>(() => second.GetResult());
            }
        }
    }

    private static byte[] Pixel(PremultipliedRgba8Image image, int x, int y)
    {
        int start = (y * (int)image.Stride) + (x * 4);
        return image.Pixels.Span.Slice(start, 4).ToArray();
    }

    /// <summary>Renders a frame of <paramref name="token"/>, and waits for its results.</summary>
    private static async Task<IReadOnlyList<RenderFrameResult>> RenderAsync(RenderSession session, Signal frames, ulong token)
    {
        session.DemandFrame(new FrameDemand(FrameDemandFlags.Force, token));
        IReadOnlyList<RenderFrameResult> results = session.DrainFrameResults();
        while (results.Count == 0)
        {
            Assert.True(await frames.WaitAsync(Token).Within());
            results = session.DrainFrameResults();
        }

        return results;
    }

    /// <summary>Renders a frame of <paramref name="token"/>, and acquires it.</summary>
    private static async Task<AcquiredFrame> RenderAndAcquireAsync(RenderSession session, Signal frames, ulong token)
    {
        IReadOnlyList<RenderFrameResult> results = await RenderAsync(session, frames, token);
        Assert.Equal([(token, RenderResult.Rendered)], results.Select(result => (result.Token, result.Disposition)));
        return Assert.IsType<AcquiredFrame>(session.AcquireFrame());
    }

    /// <summary>The size in pixels and the scale factor of the frame's exported texture.</summary>
    private static (uint Width, uint Height, double ScaleFactor) TextureSize(RenderSession session, AcquiredFrame frame)
    {
        switch (session.GetCapabilities().ExportKind)
        {
            case GpuExportKind.IoSurface:
                IoSurfaceFrame surface = frame.GetIoSurface();
                Assert.NotEqual(0, surface.Surface);
                return (surface.Width, surface.Height, surface.ScaleFactor);
            case GpuExportKind.OpaqueFd:
                OpaqueFdFrame memory = frame.GetOpaqueFd();
                Assert.True(memory.Fd >= 0);
                return (memory.Width, memory.Height, memory.ScaleFactor);
            case var kind:
                Assert.Fail($"The ring exports {kind}.");
                return default;
        }
    }
}

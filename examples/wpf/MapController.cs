// A continuous map on the MapView's window. The controller attaches a render session to the
// view's first window, and gives the session each later one. The session presents to the window
// itself, from a library thread, with a device that the library makes on the platform's default
// backend.
using System.Diagnostics;
using System.IO;
using System.Windows.Media;
using System.Windows.Threading;

using MapLibre.Native;

namespace MapLibre.Examples.Wpf;

/// <summary>The map's progress, or its error.</summary>
internal readonly record struct Status(string Message, bool Error = false);

/// <summary>
/// Owns the runtime, the map, its render session and its gesture recognizer. Every method runs on
/// the UI thread, and so do the loops that follow the library's wakes and events, which await
/// them there.
/// </summary>
internal sealed class MapController : IAsyncDisposable
{
    // The wakes and events that the library sends, which end once disposed.
    private readonly Signal redraws = new();
    private readonly Signal frames = new();
    private EventStream<RuntimeEvent>? events;

    private Runtime? runtime;
    private Map? map;
    private Task? mapReady;
    private RenderSession? session;
    private Task? sessionReady;
    private MapStyle style;
    private bool failed;

    // The view's input moves the camera through the recognizer. Its clock starts with the
    // controller, and a timer ticks it when it asks for a time rather than a frame.
    private GestureRecognizer? gestures;
    private readonly Stopwatch clock = Stopwatch.StartNew();
    private readonly DispatcherTimer tickTimer;

    // The view's latest window and its client size in pixels, and the window that the session
    // presents to.
    private nint window;
    private (int Width, int Height)? pixels;
    private nint target;

    // The size and scale that the session last got.
    private LogicalExtent? targetExtent;

    // Target changes run one at a time, in the order the view reports them.
    private Task targets = Task.CompletedTask;

    // The session's release, once the controller is disposed.
    private Task? released;

    // Whether the controller waits for WPF's next frame, to demand a frame of the session or to
    // tick the recognizer, and the last frame it handled.
    private bool rendering;
    private bool frameRequested;
    private bool ticksEachFrame;
    private TimeSpan lastFrame;

    public MapController(Dispatcher dispatcher, MapStyle style)
    {
        this.style = style;
        tickTimer = new DispatcherTimer(DispatcherPriority.Input, dispatcher);
        tickTimer.Tick += (_, _) =>
        {
            tickTimer.Stop();
            Tick();
        };
    }

    /// <summary>The scale factor of the window's display.</summary>
    public double Scale { get; private set; } = 1;

    public Status Status { get; private set; } = new("");

    public event Action<Status>? StatusChanged;

    /// <summary>Starts the map at the scale of the window's display.</summary>
    public async void Start(double scale)
    {
        Scale = scale;
        try
        {
            await StartAsync();
        }
        catch (Exception error) when (error is IMapLibreException)
        {
            Fail(error);
        }
    }

    /// <summary>Shows <paramref name="next"/>, once the map has started.</summary>
    public async void SetStyle(MapStyle next)
    {
        style = next;
        if (map is null || mapReady is not { IsCompletedSuccessfully: true })
        {
            return;
        }

        await LoadStyleAsync(map, next);
    }

    public void WindowCreated(nint window)
    {
        this.window = window;
        Retarget();
    }

    /// <summary>
    /// The window moved to a display of another scale, which changes its client size in pixels
    /// too.
    /// </summary>
    public void ScaleChanged(double scale)
    {
        Scale = scale;
        if (target == window && targets.IsCompleted)
        {
            Resize();
        }
    }

    public void WindowResized(int width, int height)
    {
        // A collapsed view has no client area to present to.
        if (width <= 0 || height <= 0)
        {
            return;
        }

        pixels = (width, height);
        if (target != window)
        {
            Retarget();
        }
        else if (targets.IsCompleted)
        {
            // While a target change runs, it applies the new size when it finishes.
            Resize();
        }
    }

    /// <summary>
    /// The view is destroying the window. The session must let go of it first, so this blocks
    /// until the release completes. That can't deadlock: the session's thread completes the
    /// release, and it never waits for the UI thread. The session keeps its tiles for the next
    /// window.
    /// </summary>
    public void WindowDestroying(nint window)
    {
        if (this.window == window)
        {
            this.window = 0;
        }

        if (target != window)
        {
            return;
        }

        target = 0;
        // Once disposed, the controller's release of the session also lets go of the window.
        if (released is not null)
        {
            _ = WaitFailure(released);
            return;
        }

        // A session that is still attaching can't release its target yet, and one that failed to
        // attach has no target.
        if (session is null || sessionReady is null || WaitFailure(sessionReady) is not null)
        {
            return;
        }

        // A session that failed reports it in its frame results.
        if (WaitFailure(session.ReleaseTargetAsync()) is { } failure)
        {
            Trace.TraceWarning($"Couldn't release the window: {failure}");
        }
    }

    /// <summary>Passes one of the view's inputs to the recognizer, and returns whether it used the input.</summary>
    public bool Input(GestureInput input)
    {
        if (gestures is null)
        {
            return false;
        }

        GestureResult result = gestures.HandleInput(input, clock.Elapsed.TotalMilliseconds);
        ScheduleTick(result);
        return result.Handled;
    }

    /// <summary>Releases the session, the map and the runtime, once their teardown finishes.</summary>
    public async ValueTask DisposeAsync()
    {
        RenderSession? session = this.session;
        Map? map = this.map;
        Runtime? runtime = this.runtime;
        this.session = null;
        this.map = null;
        this.runtime = null;
        gestures?.Dispose();
        gestures = null;
        tickTimer.Stop();
        if (rendering)
        {
            CompositionTarget.Rendering -= OnRendering;
            rendering = false;
        }

        redraws.Dispose();
        frames.Dispose();
        events?.Dispose();
        try
        {
            released = session?.ReleaseAsync() ?? Task.CompletedTask;
            await released;
            if (map is not null)
            {
                await map.ReleaseAsync();
            }

            if (runtime is not null)
            {
                await runtime.ReleaseAsync();
            }
        }
        catch (Exception error) when (error is IMapLibreException)
        {
            Trace.TraceWarning($"Couldn't release the map: {error}");
        }
    }

    private async Task StartAsync()
    {
        var runtime = new Runtime(new RuntimeOptions { CachePath = CachePath() });
        this.runtime = runtime;
        events = runtime.Events();
        LogicalSize size = LogicalSize() ?? new LogicalSize(1, 1);
        Started<Map> started = runtime.CreateMapAsync(new MapOptions
        {
            InitialExtent = Extent(size),
            MapMode = MapMode.Continuous,
            EventMask = RuntimeEvents.MapStyleLoaded | RuntimeEvents.MapLoadingFailed | RuntimeEvents.MapRenderError,
        });
        Map map = started.Object;
        this.map = map;
        mapReady = started.Ready;
        _ = FollowEventsAsync(events, map);
        _ = FollowAsync(redraws, RequestFrame);
        _ = FollowAsync(frames, DrainFrameResults);
        await started;
        // The window closed while the map started.
        if (this.map != map)
        {
            return;
        }

        gestures = map.CreateGestureRecognizer();
        await map.UpdateCameraAsync(CameraUpdateMode.Jump, new CameraOptions
        {
            Center = new LatLng(48.8584, 2.2945),
            Zoom = 15.5,
            Bearing = -30,
            Pitch = 55,
        });
        await LoadStyleAsync(map, style);
        Retarget();
    }

    private async Task LoadStyleAsync(Map map, MapStyle next)
    {
        failed = false;
        ShowStatus($"Loading {next.Name}…");
        try
        {
            await next.LoadAsync(map);
        }
        catch (Exception error) when (error is IMapLibreException)
        {
            Fail(error);
        }
    }

    // Runs `action` on the UI thread each time `signal` fires, until it's disposed.
    private static async Task FollowAsync(Signal signal, Action action)
    {
        while (await signal.WaitAsync())
        {
            action();
        }
    }

    private async Task FollowEventsAsync(EventStream<RuntimeEvent> events, Map map)
    {
        await foreach (RuntimeEvent e in events)
        {
            if (e.Source != map)
            {
                continue;
            }

            switch (e.EventType)
            {
                case RuntimeEventType.MapStyleLoaded:
                    ShowStatus("");
                    await AddTerrainAsync(map, style);
                    break;
                case RuntimeEventType.MapLoadingFailed:
                case RuntimeEventType.MapRenderError:
                    Fail(new MapException(e.Message ?? "The map failed to load."));
                    break;
            }
        }
    }

    private async Task AddTerrainAsync(Map map, MapStyle loaded)
    {
        try
        {
            await loaded.AddTerrainAsync(map);
        }
        catch (Exception error) when (error is IMapLibreException)
        {
            Fail(error);
        }
    }

    // Gives the session the view's latest window, attaching the session first if there is none.
    private void Retarget() => targets = RetargetAfter(targets);

    private async Task RetargetAfter(Task previous)
    {
        await previous;
        try
        {
            await ApplyTargetAsync();
            Resize();
        }
        catch (Exception error) when (error is IMapLibreException)
        {
            Fail(error);
        }
    }

    private async Task ApplyTargetAsync()
    {
        // The view can report its window before the map is ready to take a session.
        if (map is not { } current || mapReady is null)
        {
            return;
        }

        await mapReady;
        if (window == 0 || LogicalSize() is not { } size || window == target)
        {
            return;
        }

        target = window;
        var renderTarget = new RenderTarget.Win32Window(new Win32WindowTarget(size, window));
        if (session is null)
        {
            Started<RenderSession> attaching = current.AttachAsync(renderTarget, null, new RenderSessionAttachOptions
            {
                Driver = RenderDriverKind.CoreWorker,
                ProducerSyncKinds = GpuSyncKinds.None,
                KeepDepth = false,
                RedrawWake = redraws,
                FrameWake = frames,
            });
            session = attaching.Object;
            sessionReady = attaching.Ready;
            await attaching;
        }
        else
        {
            await session.SetTargetAsync(renderTarget);
        }

        targetExtent = Extent(size);
        // The session may have asked for frames while it attached.
        RequestFrame();
    }

    // Gives the session the view's latest size.
    private async void Resize()
    {
        if (session is null || target == 0 || LogicalSize() is not { } size || Extent(size) == targetExtent)
        {
            return;
        }

        LogicalExtent extent = Extent(size);
        targetExtent = extent;
        try
        {
            await session.ResizeAsync(extent);
        }
        catch (Exception error) when (error is IMapLibreException)
        {
            Fail(error);
        }
    }

    // Ticks the recognizer when it asks: at WPF's next frame, or at a time.
    private void ScheduleTick(GestureResult result)
    {
        ticksEachFrame = result.NextTick == GestureNextTick.Frame;
        if (ticksEachFrame)
        {
            WaitForFrame();
        }

        tickTimer.Stop();
        if (result.NextTick == GestureNextTick.At)
        {
            double delay = result.NextTickMs - clock.Elapsed.TotalMilliseconds;
            tickTimer.Interval = TimeSpan.FromMilliseconds(Math.Max(0, delay));
            tickTimer.Start();
        }
    }

    private void Tick()
    {
        if (gestures is not null)
        {
            ScheduleTick(gestures.Tick(clock.Elapsed.TotalMilliseconds));
        }
    }

    // Demands a frame at WPF's next frame. The session can't pace its frames on Windows, but the
    // desktop compositor paces WPF's to the display.
    private void RequestFrame()
    {
        if (sessionReady is not { IsCompletedSuccessfully: true })
        {
            return;
        }

        frameRequested = true;
        WaitForFrame();
    }

    // WPF renders frames only while something subscribes, so an idle map costs nothing.
    private void WaitForFrame()
    {
        if (rendering)
        {
            return;
        }

        rendering = true;
        CompositionTarget.Rendering += OnRendering;
    }

    private void OnRendering(object? sender, EventArgs e)
    {
        // WPF can raise the event more than once in a frame, so the controller waits for a frame
        // it hasn't handled.
        TimeSpan frame = ((RenderingEventArgs)e).RenderingTime;
        if (frame == lastFrame)
        {
            return;
        }

        lastFrame = frame;
        // The tick moves the camera before the demand, which shows the move.
        if (ticksEachFrame)
        {
            Tick();
        }

        if (frameRequested)
        {
            frameRequested = false;
            try
            {
                session?.DemandFrame(new FrameDemand(FrameDemandFlags.None, 0));
            }
            catch (Exception error) when (error is IMapLibreException)
            {
                Fail(error);
            }
        }

        if (!ticksEachFrame)
        {
            CompositionTarget.Rendering -= OnRendering;
            rendering = false;
        }
    }

    private void DrainFrameResults()
    {
        if (session is null)
        {
            return;
        }

        IReadOnlyList<RenderFrameResult> results = session.DrainFrameResults();
        if (results.Any(result => result.Disposition == RenderResult.Failed))
        {
            Fail(new MapException($"The map failed to render a frame: {session.GetFailure()}"));
        }
    }

    private LogicalExtent Extent(LogicalSize size) => new(size.Width, size.Height, Scale);

    private LogicalSize? LogicalSize() =>
        pixels is var (width, height)
            ? new LogicalSize(
                (uint)Math.Max(1, Math.Round(width / Scale)),
                (uint)Math.Max(1, Math.Round(height / Scale)))
            : null;

    // The map's resources stay in the user's local application data.
    private static string CachePath()
    {
        string directory = Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
            "MapLibre",
            "WpfExample");
        Directory.CreateDirectory(directory);
        return Path.Combine(directory, "cache.db");
    }

    // Once the controller shows an error, later progress doesn't replace it until another style
    // loads.
    private void ShowStatus(string message)
    {
        if (failed)
        {
            return;
        }

        Status = new Status(message);
        StatusChanged?.Invoke(Status);
    }

    private void Fail(Exception error)
    {
        Trace.TraceError($"The map failed: {error}");
        if (failed)
        {
            return;
        }

        failed = true;
        Status = new Status(error.Message, Error: true);
        StatusChanged?.Invoke(Status);
    }

    // Blocks the calling thread until the task completes, and returns its failure.
    private static Exception? WaitFailure(Task task)
    {
        try
        {
            task.GetAwaiter().GetResult();
            return null;
        }
        catch (Exception error) when (error is IMapLibreException or OperationCanceledException)
        {
            return error;
        }
    }
}

/// <summary>A failure that the map reports through its events or frame results.</summary>
internal sealed class MapException(string message) : Exception(message);

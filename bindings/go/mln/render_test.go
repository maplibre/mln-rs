package mln_test

import (
	"context"
	"encoding/json"
	"errors"
	"testing"

	"github.com/maplibre/mln-rs/bindings/go/mln"
)

// westBlueStyle is a red background with the western hemisphere filled
// blue, from inline GeoJSON, so that the map loads nothing over the network.
const westBlueStyle = `{"version":8,
 "sources":{"west":{"type":"geojson","data":{"type":"Polygon",
   "coordinates":[[[-180,-85],[0,-85],[0,85],[-180,85],[-180,-85]]]}}},
 "layers":[{"id":"bg","type":"background","paint":{"background-color":"red"}},
   {"id":"west","type":"fill","source":"west","paint":{"fill-color":"blue","fill-antialias":false}}]}`

// redStyle is a red background.
const redStyle = `{"version":8,"sources":{},"layers":[{"id":"bg","type":"background","paint":{"background-color":"red"}}]}`

// newMap returns a runtime and a map of style, 64 by 32 logical pixels in
// mode, which the test disposes of when it ends.
func newMap(t *testing.T, style string, mode mln.MapMode) (*mln.Runtime, *mln.Map) {
	t.Helper()
	rt := newRuntime(t, mln.RuntimeOptions{})
	m := createMap(t, rt, mode)
	if _, err := m.SetStyleJSON(t.Context(), json.RawMessage(style)); err != nil {
		t.Fatalf("SetStyleJSON: %v", err)
	}
	return rt, m
}

// attach attaches an offscreen session to m, which the test disposes of
// when it ends.
func attach(t *testing.T, m *mln.Map, target mln.RenderTarget, options mln.RenderSessionAttachOptions) (*mln.RenderSession, error) {
	t.Helper()
	started, err := m.Attach(target, nil, options)
	if err != nil {
		return nil, err
	}
	t.Cleanup(func() { _ = started.Object().Dispose() })
	return started.Wait(t.Context())
}

// pixel returns the color at (x, y) of image.
func pixel(image mln.PremultipliedRGBA8Image, x, y int) [4]byte {
	at := y*int(image.Stride) + x*4
	return [4]byte(image.Pixels[at : at+4])
}

func TestAStaticMapRendersOffscreenAndReadsBack(t *testing.T) {
	ctx := t.Context()
	_, m := newMap(t, westBlueStyle, mln.MapModeStatic)
	session, err := attach(t, m, mln.OffscreenTarget{LogicalSize: mln.LogicalSize{Width: 64, Height: 32}},
		mln.RenderSessionAttachOptions{Driver: mln.RenderDriverKindCoreWorker})
	if err != nil {
		t.Fatalf("Attach: %v", err)
	}
	// The image waits for the GeoJSON source's tiles, which the library's
	// threads make while this goroutine waits.
	if err := m.RequestStillImage(ctx); err != nil {
		t.Fatalf("RequestStillImage: %v", err)
	}
	image, err := session.ReadTexture(ctx)
	if err != nil {
		t.Fatalf("ReadTexture: %v", err)
	}
	if image.Width != 64 || image.Height != 32 {
		t.Fatalf("the image is %dx%d, not 64x32", image.Width, image.Height)
	}
	for _, check := range []struct {
		x, y int
		want [4]byte
	}{
		{16, 16, [4]byte{0, 0, 255, 255}},
		{48, 16, [4]byte{255, 0, 0, 255}},
	} {
		if got := pixel(image, check.x, check.y); got != check.want {
			t.Errorf("pixel (%d, %d) is %v, not %v", check.x, check.y, got, check.want)
		}
	}
}

// renderAndAcquire renders a frame of token and acquires it, waiting on
// frames for the frame's result.
func renderAndAcquire(t *testing.T, session *mln.RenderSession, frames <-chan struct{}, token uint64) *mln.AcquiredFrame {
	t.Helper()
	if err := session.DemandFrame(mln.FrameDemand{Flags: mln.FrameDemandFlagsForce, Token: token}); err != nil {
		t.Fatalf("DemandFrame: %v", err)
	}
	var results []mln.RenderFrameResult
	for len(results) == 0 {
		var err error
		if results, err = session.DrainFrameResults(); err != nil {
			t.Fatalf("DrainFrameResults: %v", err)
		}
		if len(results) == 0 {
			select {
			case <-frames:
			case <-t.Context().Done():
				t.Fatal("no frame result arrived")
			}
		}
	}
	if results[0].Token != token || results[0].Disposition != mln.RenderResultRendered {
		t.Fatalf("the frame's result is %+v, not a rendered frame of token %d", results[0], token)
	}
	frame, err := session.AcquireFrame()
	if err != nil || frame == nil {
		t.Fatalf("AcquireFrame: %v, %v", frame, err)
	}
	return frame
}

func TestAnExportedRingLendsItsFramesUntilAReleaseOrDiscardEndsThem(t *testing.T) {
	_, m := newMap(t, redStyle, mln.MapModeContinuous)
	frames := make(chan struct{}, 1)
	// Without a device, the session renders on the first of the platform's
	// backends whose device exports one of the kinds: IOSurfaces on Apple's
	// platforms, and Vulkan memory elsewhere.
	session, err := attach(t, m, mln.ExportedRingTarget{
		LogicalSize:  mln.LogicalSize{Width: 64, Height: 32},
		TextureCount: 3,
		ExportKinds:  mln.GPUExportKindsIOSurface | mln.GPUExportKindsOpaqueFd,
	}, mln.RenderSessionAttachOptions{Driver: mln.RenderDriverKindCoreWorker, FrameWake: frames})
	if errors.Is(err, mln.ErrUnsupported) {
		t.Skipf("no backend here exports frames: %v", err)
	}
	if err != nil {
		t.Fatalf("Attach: %v", err)
	}
	capabilities, err := session.Capabilities()
	if err != nil {
		t.Fatalf("Capabilities: %v", err)
	}
	finished := mln.GPUSync{Kind: mln.GPUSyncKindCPUComplete}

	// Without producer sync kinds, a frame finishes before it's acquired.
	first := renderAndAcquire(t, session, frames, 1)
	if result, err := first.Result(); err != nil || result.Token != 1 {
		t.Fatalf("Result: %+v, %v", result, err)
	}
	if sync, err := first.ProducerSync(); err != nil || sync.Kind != mln.GPUSyncKindCPUComplete {
		t.Fatalf("ProducerSync: %+v, %v", sync, err)
	}
	var width, height uint32
	var scale float64
	switch capabilities.ExportKind {
	case mln.GPUExportKindIOSurface:
		surface, err := first.IOSurface()
		if err != nil {
			t.Fatalf("IOSurface: %v", err)
		}
		width, height, scale = surface.Width, surface.Height, surface.ScaleFactor
	case mln.GPUExportKindOpaqueFd:
		memory, err := first.OpaqueFd()
		if err != nil || memory.Fd < 0 {
			t.Fatalf("OpaqueFd: %+v, %v", memory, err)
		}
		width, height, scale = memory.Width, memory.Height, memory.ScaleFactor
	default:
		t.Fatalf("the ring exports %v", capabilities.ExportKind)
	}
	size, err := mln.RenderTargetComputePhysicalSize(mln.LogicalExtent{Width: 64, Height: 32, ScaleFactor: scale})
	if err != nil {
		t.Fatalf("ComputePhysicalSize: %v", err)
	}
	if width != size.Width || height != size.Height {
		t.Errorf("the texture is %dx%d, not the ring's %dx%d", width, height, size.Width, size.Height)
	}
	// A view holds the frame, so a release fails and leaves it to release
	// again once the view ends.
	view, err := first.ViewBegin()
	if err != nil {
		t.Fatalf("ViewBegin: %v", err)
	}
	if err := first.Release(finished); !errors.Is(err, mln.ErrBusy) {
		t.Fatalf("Release while viewed: %v, not ErrBusy", err)
	}
	view.Close()
	if err := first.Release(finished); err != nil {
		t.Fatalf("Release: %v", err)
	}
	if _, err := first.Result(); !errors.Is(err, mln.ErrInvalidState) {
		t.Fatalf("Result of a released frame: %v, not ErrInvalidState", err)
	}

	// A discard ends the frame even while a view of it is open.
	second := renderAndAcquire(t, session, frames, 2)
	secondView, err := second.ViewBegin()
	if err != nil {
		t.Fatalf("ViewBegin: %v", err)
	}
	if err := second.Discard(); err != nil {
		t.Fatalf("Discard: %v", err)
	}
	if _, err := second.Result(); !errors.Is(err, mln.ErrInvalidState) {
		t.Fatalf("Result of a discarded frame: %v, not ErrInvalidState", err)
	}
	secondView.Close()
}

func TestAnOffscreenSessionRendersADemandedFrame(t *testing.T) {
	ctx := t.Context()
	rt, m := newMap(t, redStyle, mln.MapModeContinuous)
	frames := make(chan struct{}, 1)
	session, err := attach(t, m, mln.OffscreenTarget{LogicalSize: mln.LogicalSize{Width: 64, Height: 32}},
		mln.RenderSessionAttachOptions{Driver: mln.RenderDriverKindCoreWorker, FrameWake: frames})
	if err != nil {
		t.Fatalf("Attach: %v", err)
	}
	if err := session.DemandFrame(mln.FrameDemand{Flags: mln.FrameDemandFlagsForce, Token: 7}); err != nil {
		t.Fatalf("DemandFrame: %v", err)
	}
	var results []mln.RenderFrameResult
	for len(results) == 0 {
		if results, err = session.DrainFrameResults(); err != nil {
			t.Fatalf("DrainFrameResults: %v", err)
		}
		if len(results) == 0 {
			select {
			case <-frames:
			case <-ctx.Done():
				t.Fatal("no frame result arrived")
			}
		}
	}
	if len(results) != 1 || results[0].Token != 7 || results[0].Disposition != mln.RenderResultRendered {
		t.Fatalf("the results are %+v, not one rendered frame of token 7", results)
	}
	image, err := session.ReadTexture(ctx)
	if err != nil {
		t.Fatalf("ReadTexture: %v", err)
	}
	if got := pixel(image, 0, 0); got != [4]byte{255, 0, 0, 255} {
		t.Errorf("pixel (0, 0) is %v, not red", got)
	}
	// Each release ends its object's teardown, after which a dispose
	// does nothing.
	for _, release := range []func(context.Context) error{session.Release, m.Release, rt.Release} {
		if err := release(ctx); err != nil {
			t.Fatalf("Release: %v", err)
		}
	}
}

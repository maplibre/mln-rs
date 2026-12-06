package mln_test

import (
	"encoding/json"
	"errors"
	"io"
	"testing"

	"github.com/maplibre/mln-rs/bindings/go/mln"
)

func TestASourceTypesStreamEndsOnceItsBuilderCloses(t *testing.T) {
	builder := mln.NewRegistryBuilder()
	requests, err := builder.TileRequests(mln.PluginSourceTypeOptions{
		Name: "test.go-source", Kind: mln.PluginSourceKindOptionsRaster{},
	})
	if err != nil {
		t.Fatalf("TileRequests: %v", err)
	}
	builder.Close()
	if _, err := requests.Next(t.Context()); !errors.Is(err, io.EOF) {
		t.Fatalf("Next returned %v, not io.EOF", err)
	}
}

func TestAKindsOptionsReachTheLibrary(t *testing.T) {
	builder := mln.NewRegistryBuilder()
	defer builder.Close()
	cases := []struct {
		name   string
		buffer uint32
		err    error
	}{
		// A buffer this wide overflows a 512 pixel tile's coordinates.
		{"too wide", 70000, mln.ErrInvalidArgument},
		{"fits", 64, nil},
	}
	for _, c := range cases {
		stream, err := builder.TileRequests(mln.PluginSourceTypeOptions{
			Name: "test.go-source",
			Kind: mln.PluginSourceKindOptionsGeometry{Buffer: new(c.buffer)},
		})
		if !errors.Is(err, c.err) {
			t.Errorf("%s: TileRequests returned %v, not %v", c.name, err, c.err)
		}
		if stream != nil {
			defer stream.Close()
		}
	}
}

// pluginStyle is a red background with a fill from a source of the plugin
// source type test.go-source, in the color of its features' property.
const pluginStyle = `{"version":8,
 "sources":{"plugin":{"type":"test.go-source"}},
 "layers":[{"id":"bg","type":"background","paint":{"background-color":"red"}},
   {"id":"fill","type":"fill","source":"plugin",
    "paint":{"fill-color":["get","color"],"fill-antialias":false}}]}`

// blueTile is a tile's GeoJSON that covers it with a blue feature.
const blueTile = `{"type":"FeatureCollection","features":[{"type":"Feature",
 "properties":{"color":"blue"},
 "geometry":{"type":"Polygon","coordinates":[[[-179,-85],[179,-85],[179,85],[-179,85],[-179,-85]]]}}]}`

func TestAPluginSourceServesTheTilesThatAMapDraws(t *testing.T) {
	ctx := t.Context()
	builder := mln.NewRegistryBuilder()
	defer builder.Close()
	if err := builder.RegisterBuiltins(); err != nil {
		t.Fatalf("RegisterBuiltins: %v", err)
	}
	requests, err := builder.TileRequests(mln.PluginSourceTypeOptions{
		Name: "test.go-source", Kind: mln.PluginSourceKindOptionsGeometry{},
	})
	if err != nil {
		t.Fatalf("TileRequests: %v", err)
	}
	defer requests.Close()
	registry, err := builder.Build()
	if err != nil {
		t.Fatalf("Build: %v", err)
	}
	defer registry.Close()
	rt := newRuntime(t, mln.RuntimeOptions{Registry: registry})
	m := createMap(t, rt, mln.MapModeStatic)
	if _, err := m.SetStyleJSON(ctx, json.RawMessage(pluginStyle)); err != nil {
		t.Fatalf("SetStyleJSON: %v", err)
	}
	session, err := attach(t, m, mln.OffscreenTarget{LogicalSize: mln.LogicalSize{Width: 64, Height: 32}},
		mln.RenderSessionAttachOptions{Driver: mln.RenderDriverKindCoreWorker})
	if err != nil {
		t.Fatalf("Attach: %v", err)
	}

	// The source answers each fetch, which the still image waits for, while
	// the test waits for the image.
	served := make(chan error, 1)
	go func() {
		for requested, err := range requests.All(ctx) {
			if err != nil {
				served <- err
				return
			}
			if requested.Info.SourceID != "plugin" {
				requested.Request.Close()
				continue
			}
			response := mln.PluginTileJSON{JSON: json.RawMessage(blueTile)}
			if err := requested.Request.Deliver(response); err != nil {
				served <- err
				return
			}
		}
		served <- nil
	}()
	if err := m.RequestStillImage(ctx); err != nil {
		t.Fatalf("RequestStillImage: %v", err)
	}
	image, err := session.ReadTexture(ctx)
	if err != nil {
		t.Fatalf("ReadTexture: %v", err)
	}
	if got := pixel(image, 32, 16); got != [4]byte{0, 0, 255, 255} {
		t.Errorf("the tile's pixel is %v, not blue", got)
	}
	requests.Close()
	if err := <-served; err != nil {
		t.Fatalf("the source's answer: %v", err)
	}
}

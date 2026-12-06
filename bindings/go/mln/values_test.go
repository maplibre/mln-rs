package mln_test

import (
	"bytes"
	"encoding/json"
	"math"
	"path/filepath"
	"reflect"
	"testing"

	"github.com/maplibre/mln-rs/bindings/go/mln"
)

// sameJSON reports whether a and b hold the same JSON value.
func sameJSON(t *testing.T, a, b json.RawMessage) bool {
	t.Helper()
	var x, y any
	if err := json.Unmarshal(a, &x); err != nil {
		t.Fatalf("%s: %v", a, err)
	}
	if err := json.Unmarshal(b, &y); err != nil {
		t.Fatalf("%s: %v", b, err)
	}
	return reflect.DeepEqual(x, y)
}

func TestAStyleExpressionReportsWhatItReadsAndEvaluates(t *testing.T) {
	cases := []struct {
		name       string
		expression string
		inputs     mln.StyleExpressionInputs
		info       mln.StyleExpressionInfo
		want       string
	}{
		{
			"zoom", `["interpolate", ["linear"], ["zoom"], 0, 0, 10, 100]`,
			mln.StyleExpressionInputs{Zoom: new(5.0)},
			mln.StyleExpressionInfo{IsFeatureConstant: true}, `50`,
		},
		{
			"a feature's property", `["get", "name"]`,
			mln.StyleExpressionInputs{Feature: json.RawMessage(
				`{"type": "Feature", "properties": {"name": "west"}, "geometry": {"type": "Point", "coordinates": [0, 0]}}`,
			)},
			mln.StyleExpressionInfo{IsZoomConstant: true}, `"west"`,
		},
		{
			"global state", `["global-state", "count"]`,
			mln.StyleExpressionInputs{GlobalState: json.RawMessage(`{"count": [1, 2]}`)},
			mln.StyleExpressionInfo{IsFeatureConstant: true, IsZoomConstant: true}, `[1, 2]`,
		},
	}
	for _, c := range cases {
		expression, err := mln.NewStyleExpression(json.RawMessage(c.expression), mln.StyleExpressionOptions{})
		if err != nil {
			t.Fatalf("%s: NewStyleExpression: %v", c.name, err)
		}
		if info := expression.Info(); info != c.info {
			t.Errorf("%s: the expression reads %+v, not %+v", c.name, info, c.info)
		}
		value, err := expression.Evaluate(c.inputs)
		if err != nil {
			t.Fatalf("%s: Evaluate: %v", c.name, err)
		}
		if !sameJSON(t, value, json.RawMessage(c.want)) {
			t.Errorf("%s: the expression evaluates to %s, not %s", c.name, value, c.want)
		}
		expression.Close()
	}
}

func TestGestureInputsAndEventsCrossAsTheUnionsTypes(t *testing.T) {
	_, m := newMap(t, redStyle, mln.MapModeStatic)
	recognizer, err := m.CreateGestureRecognizer(mln.GestureOptions{
		Axes: mln.GestureAxes{Zoom: mln.GestureAxisOptions{Notches: []mln.GestureNotch{{Spacing: 1, Kind: 7}}}},
	})
	if err != nil {
		t.Fatalf("CreateGestureRecognizer: %v", err)
	}
	defer recognizer.Close()
	position := mln.ScreenPoint{X: 10, Y: 20}
	pressed, err := recognizer.HandleInput(mln.GesturePointerDown{
		ID: 1, Kind: mln.PointerKindMouse, Position: position, DragAction: mln.GestureDragActionPan,
	}, 0)
	if err != nil {
		t.Fatalf("HandleInput: %v", err)
	}
	if !pressed.Handled || len(pressed.Events) != 0 {
		t.Fatalf("a press gives %+v", pressed)
	}
	lifted, err := recognizer.HandleInput(mln.GestureInputPointerUp{ID: 1, Position: position}, 10)
	if err != nil {
		t.Fatalf("HandleInput: %v", err)
	}
	want := []mln.GestureEvent{mln.GestureEventTap{ID: 1, Position: position}}
	if !reflect.DeepEqual(lifted.Events, want) {
		t.Fatalf("a release gives the events %#v, not %#v", lifted.Events, want)
	}
}

func TestAnOfflineRegionKeepsItsDefinitionAndMetadata(t *testing.T) {
	ctx := t.Context()
	path := filepath.Join(t.TempDir(), "cache.db")
	rt := newRuntime(t, mln.RuntimeOptions{CachePath: &path})
	definition := mln.OfflineGeometryRegionDefinition{
		StyleURL:   "test://style.json",
		Geometry:   json.RawMessage(`{"type": "Point", "coordinates": [1.5, 2.5]}`),
		MinZoom:    0,
		MaxZoom:    2,
		PixelRatio: 1,
	}
	metadata := []byte{0, 1, 2, 255}
	created, err := rt.CreateOfflineRegion(ctx, definition, metadata)
	if err != nil {
		t.Fatalf("CreateOfflineRegion: %v", err)
	}
	found, err := rt.OfflineRegion(ctx, created.ID)
	if err != nil || found == nil {
		t.Fatalf("OfflineRegion: %v, %v", found, err)
	}
	for _, info := range []mln.OfflineRegionInfo{created, *found} {
		got, ok := info.Definition.(mln.OfflineGeometryRegionDefinition)
		if !ok {
			t.Fatalf("the region's definition is %#v", info.Definition)
		}
		if !sameJSON(t, got.Geometry, definition.Geometry) {
			t.Errorf("the region's geometry is %s, not %s", got.Geometry, definition.Geometry)
		}
		got.Geometry = definition.Geometry
		if !reflect.DeepEqual(got, definition) || !bytes.Equal(info.Metadata, metadata) {
			t.Errorf("the region is %+v with %v, not %+v with %v", got, info.Metadata, definition, metadata)
		}
	}
	missing, err := rt.OfflineRegion(ctx, created.ID+1)
	if err != nil || missing != nil {
		t.Errorf("a region that isn't there is %v, %v, not nil", missing, err)
	}
}

func TestAProjectionConvertsListsBothWays(t *testing.T) {
	_, m := newMap(t, redStyle, mln.MapModeStatic)
	projection, err := mln.NewMapProjection(m, nil)
	if err != nil {
		t.Fatalf("NewMapProjection: %v", err)
	}
	defer projection.Close()
	coordinates := []mln.LatLng{{Latitude: 0, Longitude: 0}, {Latitude: 10, Longitude: -20}, {Latitude: -30, Longitude: 40}}
	points, err := projection.PixelsForLatLngs(coordinates)
	if err != nil || len(points) != len(coordinates) {
		t.Fatalf("PixelsForLatLngs: %v, %v", points, err)
	}
	back, err := projection.LatLngsForPixels(points)
	if err != nil || len(back) != len(coordinates) {
		t.Fatalf("LatLngsForPixels: %v, %v", back, err)
	}
	for i, coordinate := range coordinates {
		if math.Abs(back[i].Latitude-coordinate.Latitude) > 1e-6 || math.Abs(back[i].Longitude-coordinate.Longitude) > 1e-6 {
			t.Errorf("%+v projects back to %+v", coordinate, back[i])
		}
	}
	if points, err := projection.PixelsForLatLngs(nil); err != nil || len(points) != 0 {
		t.Errorf("no coordinates project to %v, %v", points, err)
	}
}

func TestAnOptionalResultIsNilForNone(t *testing.T) {
	ctx := t.Context()
	_, m := newMap(t, redStyle, mln.MapModeStatic)
	missing, err := m.StyleLayer(ctx, "missing")
	if err != nil || missing != nil {
		t.Errorf("a missing layer is %v, %v, not nil", missing, err)
	}
	layer, err := m.StyleLayer(ctx, "bg")
	if err != nil || layer == nil || layer.ID != "bg" || layer.LayerType != "background" || layer.SourceID != nil {
		t.Errorf("the background layer is %+v, %v", layer, err)
	}
}

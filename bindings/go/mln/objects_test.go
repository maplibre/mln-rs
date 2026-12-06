package mln_test

import (
	"context"
	"encoding/json"
	"errors"
	"testing"

	"github.com/maplibre/mln-rs/bindings/go/mln"
)

func TestASecondReleaseFailsAndADisposeAfterAnyTeardownDoesNothing(t *testing.T) {
	ctx := t.Context()
	teardowns := []struct {
		name string
		end  func(*mln.Runtime) error
	}{
		{"release", func(rt *mln.Runtime) error { return rt.Release(ctx) }},
		{"dispose", (*mln.Runtime).Dispose},
	}
	for _, first := range teardowns {
		rt, err := mln.NewRuntime(mln.RuntimeOptions{})
		if err != nil {
			t.Fatalf("NewRuntime: %v", err)
		}
		if err := first.end(rt); err != nil {
			t.Fatalf("%s: %v", first.name, err)
		}
		if err := rt.Release(ctx); !errors.Is(err, mln.ErrInvalidState) {
			t.Errorf("after a %s, a release returned %v, not ErrInvalidState", first.name, err)
		}
		if err := rt.Dispose(); err != nil {
			t.Errorf("after a %s, a dispose returned %v", first.name, err)
		}
	}
}

func TestAFailedStartReturnsItsError(t *testing.T) {
	ctx := t.Context()
	rt, err := mln.NewRuntime(mln.RuntimeOptions{})
	if err != nil {
		t.Fatalf("NewRuntime: %v", err)
	}
	if err := rt.Release(ctx); err != nil {
		t.Fatalf("Release: %v", err)
	}
	err = rt.RunCacheDatabaseOperation(ctx, mln.CacheDatabaseOperationClear)
	if !errors.Is(err, mln.ErrInvalidState) {
		t.Fatalf("an operation of a released runtime returned %v, not ErrInvalidState", err)
	}
}

func TestADoneContextStartsNothing(t *testing.T) {
	rt, err := mln.NewRuntime(mln.RuntimeOptions{})
	if err != nil {
		t.Fatalf("NewRuntime: %v", err)
	}
	ctx, cancel := context.WithCancel(t.Context())
	cancel()
	if err := rt.Release(ctx); !errors.Is(err, context.Canceled) {
		t.Fatalf("a release with a done context returned %v, not its error", err)
	}
	if err := rt.Release(t.Context()); err != nil {
		t.Fatalf("the release that the done context left to do: %v", err)
	}
}

func TestAStartedObjectIsThereAtOnceAndWaitsUntilReady(t *testing.T) {
	rt := newRuntime(t, mln.RuntimeOptions{})
	started, err := rt.CreateMap(mln.MapOptions{
		InitialExtent: mln.LogicalExtent{Width: 64, Height: 32, ScaleFactor: 1},
	})
	if err != nil {
		t.Fatalf("CreateMap: %v", err)
	}
	object := started.Object()
	t.Cleanup(func() { _ = object.Dispose() })
	if object == nil {
		t.Fatal("the started map is nil")
	}
	ready, err := started.Wait(t.Context())
	if err != nil || ready != object {
		t.Fatalf("the wait returned %p and %v, not the started map %p", ready, err, object)
	}
}

func TestAnEventsMapIsTheCallersOwn(t *testing.T) {
	ctx := t.Context()
	rt := newRuntime(t, mln.RuntimeOptions{})
	events, err := rt.Events(ctx)
	if err != nil {
		t.Fatalf("Events: %v", err)
	}
	t.Cleanup(events.Close)
	m := createMap(t, rt, mln.MapModeStatic)
	if _, err := m.SetStyleJSON(ctx, json.RawMessage(redStyle)); err != nil {
		t.Fatalf("SetStyleJSON: %v", err)
	}
	for event, err := range events.All(ctx) {
		if err != nil {
			t.Fatalf("Next: %v", err)
		}
		if event.EventType == mln.RuntimeEventTypeMapStyleLoaded {
			if event.Source != m {
				t.Fatalf("the event's map is %p, not the caller's %p", event.Source, m)
			}
			return
		}
	}
	t.Fatal("the events ended before the style loaded")
}

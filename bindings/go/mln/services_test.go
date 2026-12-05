package mln_test

import (
	"context"
	"errors"
	"net/http"
	"net/http/httptest"
	"testing"

	"github.com/maplibre/mln-rs/bindings/go/mln"
)

const styleURL = "test://style.json"

// emptyStyle is a style without sources or layers.
const emptyStyle = `{"version":8,"sources":{},"layers":[]}`

// served is a request that a styleServer received.
type served struct {
	path, query, header string
}

// styleServer returns a local HTTP server that serves emptyStyle, and the
// requests that it receives, with their X-Test header.
func styleServer(t *testing.T) (*httptest.Server, <-chan served) {
	t.Helper()
	requests := make(chan served, 16)
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		select {
		case requests <- served{r.URL.Path, r.URL.RawQuery, r.Header.Get("X-Test")}:
		default:
		}
		w.Header().Set("Content-Type", "application/json")
		_, _ = w.Write([]byte(emptyStyle))
	}))
	t.Cleanup(server.Close)
	return server, requests
}

func TestATransformRewritesTheRequestsThatReachTheNetwork(t *testing.T) {
	ctx := t.Context()
	server, requests := styleServer(t)
	style := server.URL + "/style.json"
	cases := []struct {
		name string
		// set sets the transform, and returns the URL that the map loads.
		set  func(rt *mln.Runtime) (string, error)
		want served
	}{
		{"a URL's callback", func(rt *mln.Runtime) (string, error) {
			return styleURL, rt.SetResourceTransform(ctx, mln.ResourceTransform{
				Callback: func(kind mln.ResourceKind, url string) *string {
					if kind != mln.ResourceKindStyle || url != styleURL {
						return nil
					}
					return new(style + "?from=callback")
				},
			})
		}, served{"/style.json", "from=callback", ""}},
		{"a URL's rules", func(rt *mln.Runtime) (string, error) {
			return style, rt.SetResourceTransform(ctx, mln.ResourceTransform{
				Rules: []mln.ResourceTransformRule{{
					Kinds:      mln.ResourceKindsStyle,
					URL:        style,
					Parameters: []mln.URLQueryParameter{{Name: "from", Value: "rules"}},
				}},
			})
		}, served{"/style.json", "from=rules", ""}},
		{"a URL's callback that panics", func(rt *mln.Runtime) (string, error) {
			return style, rt.SetResourceTransform(ctx, mln.ResourceTransform{
				Callback: func(mln.ResourceKind, string) *string { panic("a transform's bug") },
			})
		}, served{"/style.json", "", ""}},
		{"headers' callback", func(rt *mln.Runtime) (string, error) {
			return style, rt.SetHTTPHeaderTransform(ctx, mln.HTTPHeaderTransform{
				Callback: func(kind mln.ResourceKind, url string) []mln.HTTPHeader {
					if kind != mln.ResourceKindStyle || url != style {
						return nil
					}
					return []mln.HTTPHeader{{Name: "X-Test", Value: "callback"}}
				},
			})
		}, served{"/style.json", "", "callback"}},
		{"headers' rules", func(rt *mln.Runtime) (string, error) {
			return style, rt.SetHTTPHeaderTransform(ctx, mln.HTTPHeaderTransform{
				Rules: []mln.HTTPHeaderRule{{
					Flags:   mln.URLMatchFlagsGlob,
					URL:     server.URL + "/**",
					Headers: []mln.HTTPHeader{{Name: "X-Test", Value: "rules"}},
				}},
			})
		}, served{"/style.json", "", "rules"}},
	}
	for _, c := range cases {
		rt := newRuntime(t, mln.RuntimeOptions{})
		url, err := c.set(rt)
		if err != nil {
			t.Fatalf("%s: %v", c.name, err)
		}
		m := createMap(t, rt, mln.MapModeStatic)
		if _, err := m.SetStyleURL(ctx, url); err != nil {
			t.Fatalf("%s: SetStyleURL: %v", c.name, err)
		}
		select {
		case got := <-requests:
			if got != c.want {
				t.Errorf("%s: the server received %+v, not %+v", c.name, got, c.want)
			}
		case <-ctx.Done():
			t.Fatalf("%s: the server received no request", c.name)
		}
	}
}

// styleResponse is a response that serves emptyStyle.
func styleResponse() mln.ResourceResponse {
	return mln.ResourceResponse{Status: mln.ResourceResponseStatusOk, Bytes: []byte(emptyStyle)}
}

func TestAProviderServesADownloadThatEventsReport(t *testing.T) {
	ctx := t.Context()
	path := t.TempDir() + "/cache.db"
	rt := newRuntime(t, mln.RuntimeOptions{CachePath: &path})
	events, err := rt.Events(ctx)
	if err != nil {
		t.Fatalf("Events: %v", err)
	}
	t.Cleanup(events.Close)
	requests, err := rt.ResourceRequests(ctx, mln.ResourceProvider{
		Routes: []mln.ResourceRoute{{Flags: mln.URLMatchFlagsGlob, URL: "test://**"}},
	})
	if err != nil {
		t.Fatalf("ResourceRequests: %v", err)
	}
	t.Cleanup(requests.Close)
	world := mln.LatLngBounds{
		Southwest: mln.LatLng{Latitude: -10, Longitude: -10},
		Northeast: mln.LatLng{Latitude: 10, Longitude: 10},
	}
	region, err := rt.CreateOfflineRegion(ctx, mln.OfflineTilePyramidRegionDefinition{
		StyleURL: styleURL, Bounds: world, PixelRatio: 1,
	}, nil)
	if err != nil {
		t.Fatalf("CreateOfflineRegion: %v", err)
	}
	if err := rt.SetOfflineRegionObserved(ctx, region.ID, mln.RuntimeEventsOfflineRegionStatusChanged); err != nil {
		t.Fatalf("SetOfflineRegionObserved: %v", err)
	}
	if err := rt.SetOfflineRegionDownloadState(ctx, region.ID, mln.OfflineRegionDownloadStateActive); err != nil {
		t.Fatalf("SetOfflineRegionDownloadState: %v", err)
	}

	requested, err := requests.Next(ctx)
	if err != nil {
		t.Fatalf("Next: %v", err)
	}
	if requested.Info.RequestedURL != styleURL || requested.Info.Kind != mln.ResourceKindStyle {
		t.Fatalf("the request is %+v", requested.Info)
	}
	if err := requested.Request.Complete(styleResponse()); err != nil {
		t.Fatalf("Complete: %v", err)
	}

	for event, err := range events.All(ctx) {
		if err != nil {
			t.Fatalf("Next: %v", err)
		}
		status, ok := event.Payload.(mln.RuntimeEventOfflineRegionStatus)
		if !ok || status.RegionID != region.ID || !status.Status.Complete {
			continue
		}
		if event.EventType != mln.RuntimeEventTypeOfflineRegionStatusChanged || event.Source != nil || event.Generation != 0 {
			t.Errorf("the download's last event is %+v", event)
		}
		return
	}
	t.Fatal("the events ended before the download did")
}

func TestAWaitForARequestsCancellationEndsOnceTheMapCancelsIt(t *testing.T) {
	ctx := t.Context()
	rt := newRuntime(t, mln.RuntimeOptions{})
	requests, err := rt.ResourceRequests(ctx, mln.ResourceProvider{
		Routes: []mln.ResourceRoute{{Flags: mln.URLMatchFlagsGlob, URL: "test://**"}},
	})
	if err != nil {
		t.Fatalf("ResourceRequests: %v", err)
	}
	t.Cleanup(requests.Close)
	m := createMap(t, rt, mln.MapModeStatic)
	// The style's load waits for the request's answer, which never comes:
	// the map's release ends it.
	loaded := make(chan struct{})
	go func() {
		_, _ = m.SetStyleURL(ctx, styleURL)
		close(loaded)
	}()
	defer func() { <-loaded }()
	requested, err := requests.Next(ctx)
	if err != nil {
		t.Fatalf("Next: %v", err)
	}
	request := requested.Request
	defer request.Close()

	// A wait whose context is done before it starts waits for nothing, so
	// the later wait is the only one.
	done, cancel := context.WithCancel(ctx)
	cancel()
	if _, err := request.WaitForCancellation(done); !errors.Is(err, context.Canceled) {
		t.Fatalf("a wait with a done context returned %v, not its error", err)
	}
	type outcome struct {
		cancelled bool
		err       error
	}
	waited := make(chan outcome)
	go func() {
		cancelled, err := request.WaitForCancellation(ctx)
		waited <- outcome{cancelled, err}
	}()
	// The map's release cancels its loads, before or while the wait waits.
	if err := m.Release(ctx); err != nil {
		t.Fatalf("Release: %v", err)
	}
	if got := <-waited; !got.cancelled || got.err != nil {
		t.Fatalf("the wait for the request's cancellation returned %+v", got)
	}
}

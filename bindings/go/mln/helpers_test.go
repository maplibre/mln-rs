package mln_test

import (
	"errors"
	"io"
	"os"
	"path/filepath"
	"testing"

	"github.com/maplibre/mln-rs/bindings/go/mln"
)

// corruptCache returns the path of a cache database file that isn't a
// database, which a runtime that opens it logs about, as an error and a
// warning, before it starts an empty one.
func corruptCache(t *testing.T) string {
	t.Helper()
	path := filepath.Join(t.TempDir(), "cache.db")
	writeCorruptCache(t, path)
	return path
}

func writeCorruptCache(t *testing.T, path string) {
	t.Helper()
	data := make([]byte, 0, 1400)
	for range 100 {
		data = append(data, "not a database"...)
	}
	if err := os.WriteFile(path, data, 0o600); err != nil {
		t.Fatal(err)
	}
}

// openCache opens the cache database at path, and waits until the runtime
// has, then releases the runtime.
func openCache(t *testing.T, path string) {
	t.Helper()
	ctx := t.Context()
	rt, err := mln.NewRuntime(mln.RuntimeOptions{CachePath: &path})
	if err != nil {
		t.Fatalf("NewRuntime: %v", err)
	}
	if err := rt.RunCacheDatabaseOperation(ctx, mln.CacheDatabaseOperationPack); err != nil {
		t.Fatalf("RunCacheDatabaseOperation: %v", err)
	}
	if err := rt.Release(ctx); err != nil {
		t.Fatalf("Release: %v", err)
	}
}

// synchronousLogs makes the library log every message on the thread that
// logs it, so that a stream has it by the time the call that logs it
// returns, until the test ends, which leaves no log handler behind.
func synchronousLogs(t *testing.T) {
	t.Helper()
	mln.LoggingSetAsyncSeverityMask(0)
	t.Cleanup(func() {
		mln.LoggingClearCallback()
		mln.LoggingSetAsyncSeverityMask(mln.LogSeveritiesDefault)
	})
}

// logMessages returns a stream of the library's log messages, which the
// test closes when it ends.
func logMessages(t *testing.T) *mln.Stream[mln.LogMessage] {
	t.Helper()
	messages, err := mln.LoggingMessages(mln.LogHandler{})
	if err != nil {
		t.Fatalf("LoggingMessages: %v", err)
	}
	t.Cleanup(messages.Close)
	return messages
}

// rest returns the items of stream until it ends without an error.
func rest[T any](t *testing.T, stream *mln.Stream[T]) []T {
	t.Helper()
	var items []T
	for {
		item, err := stream.Next(t.Context())
		if errors.Is(err, io.EOF) {
			return items
		}
		if err != nil {
			t.Fatalf("Next: %v", err)
		}
		items = append(items, item)
	}
}

// newRuntime returns a runtime of options, which the test disposes of when
// it ends.
func newRuntime(t *testing.T, options mln.RuntimeOptions) *mln.Runtime {
	t.Helper()
	rt, err := mln.NewRuntime(options)
	if err != nil {
		t.Fatalf("NewRuntime: %v", err)
	}
	t.Cleanup(func() { _ = rt.Dispose() })
	return rt
}

// createMap returns a map of rt, 64 by 32 logical pixels in mode, which the
// test disposes of when it ends.
func createMap(t *testing.T, rt *mln.Runtime, mode mln.MapMode) *mln.Map {
	t.Helper()
	started, err := rt.CreateMap(mln.MapOptions{
		InitialExtent: mln.LogicalExtent{Width: 64, Height: 32, ScaleFactor: 1},
		MapMode:       mode,
	})
	if err != nil {
		t.Fatalf("CreateMap: %v", err)
	}
	t.Cleanup(func() { _ = started.Object().Dispose() })
	m, err := started.Wait(t.Context())
	if err != nil {
		t.Fatalf("CreateMap's wait: %v", err)
	}
	return m
}

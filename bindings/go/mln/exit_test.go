package mln_test

import (
	"context"
	"fmt"
	"os"
	"os/exec"
	"strings"
	"testing"

	"github.com/maplibre/mln-rs/bindings/go/mln"
)

// exitCaseVariable names the case of exits that a child process of
// TestTheProcessExitsWithTheLibraryLive runs instead of the tests.
const exitCaseVariable = "MLN_GO_TEST_EXIT_CASE"

// exits are the states of the library that the process exits in, by name,
// with the cache that they open.
var exits = map[string]func(cache string){
	"live objects and a stream that nobody reads": func(cache string) {
		_, _ = mln.LoggingMessages(mln.LogHandler{PlatformSeverities: mln.LogSeveritiesAll})
		for range 8 {
			_, _ = mln.NewRuntime(mln.RuntimeOptions{CachePath: &cache})
		}
	},
	"a goroutine waiting on a stream": func(string) {
		messages, _ := mln.LoggingMessages(mln.LogHandler{})
		waiting := make(chan struct{})
		go func() {
			close(waiting)
			_, _ = messages.Next(context.Background())
		}()
		<-waiting
	},
	"a goroutine waiting on a completion": func(cache string) {
		rt, _ := mln.NewRuntime(mln.RuntimeOptions{CachePath: &cache})
		waiting := make(chan struct{})
		go func() {
			close(waiting)
			_ = rt.RunCacheDatabaseOperation(context.Background(), mln.CacheDatabaseOperationPack)
		}()
		<-waiting
	},
	"logs from the library's threads as it exits": func(cache string) {
		mln.LoggingSetAsyncSeverityMask(mln.LogSeveritiesAll)
		_, _ = mln.LoggingMessages(mln.LogHandler{})
		for range 8 {
			rt, _ := mln.NewRuntime(mln.RuntimeOptions{CachePath: &cache})
			_ = rt.Dispose()
		}
	},
}

func TestMain(m *testing.M) {
	if name := os.Getenv(exitCaseVariable); name != "" {
		exits[name](os.Args[len(os.Args)-1])
		os.Exit(0)
	}
	os.Exit(m.Run())
}

func TestTheProcessExitsWithTheLibraryLive(t *testing.T) {
	executable, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	for name := range exits {
		cache := corruptCache(t)
		child := exec.CommandContext(t.Context(), executable, "-test.run=^$", cache)
		child.Env = append(os.Environ(), fmt.Sprintf("%s=%s", exitCaseVariable, name))
		output, err := child.CombinedOutput()
		if err != nil || strings.Contains(string(output), "panic") || strings.Contains(string(output), "fatal error") {
			t.Errorf("%s: the process ended with %v:\n%s", name, err, output)
		}
	}
}

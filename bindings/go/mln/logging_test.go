package mln_test

import (
	"context"
	"errors"
	"io"
	"slices"
	"strings"
	"testing"

	"github.com/maplibre/mln-rs/bindings/go/mln"
)

// databaseSeverities returns the severities of the messages about the
// cache database among messages.
func databaseSeverities(messages []mln.LogMessage) []mln.LogSeverity {
	var severities []mln.LogSeverity
	for _, message := range messages {
		if message.Event == mln.LogEventDatabase {
			severities = append(severities, message.Severity)
		}
	}
	return severities
}

// sameMessage reports whether a and b say the same.
func sameMessage(a, b mln.LogMessage) bool {
	sameCode := (a.Code == nil) == (b.Code == nil) && (a.Code == nil || *a.Code == *b.Code)
	return a.Severity == b.Severity && a.Event == b.Event && a.Message == b.Message && sameCode
}

func TestLogMessagesArriveInOrderAsItems(t *testing.T) {
	synchronousLogs(t)
	messages := logMessages(t)
	openCache(t, corruptCache(t))
	mln.LoggingClearCallback()
	received := rest(t, messages)
	want := []mln.LogSeverity{mln.LogSeverityError, mln.LogSeverityWarning}
	if got := databaseSeverities(received); !slices.Equal(got, want) {
		t.Fatalf("the database's messages are %v, not %v", got, want)
	}
	first := received[slices.IndexFunc(received, func(m mln.LogMessage) bool { return m.Event == mln.LogEventDatabase })]
	if !strings.Contains(first.Message, "file is not a database") {
		t.Errorf("the message is %q", first.Message)
	}
	// A database error's code is SQLite's: SQLITE_NOTADB.
	if first.Code == nil || *first.Code != 26 {
		t.Errorf("the message's code is %v, not 26", first.Code)
	}
}

func TestEndingTheHandlerEndsAWaitingConsumer(t *testing.T) {
	synchronousLogs(t)
	ends := []struct {
		name string
		end  func(t *testing.T)
	}{
		{"replaced", func(t *testing.T) { logMessages(t) }},
		{"cleared", func(*testing.T) { mln.LoggingClearCallback() }},
		{"closed", nil},
	}
	for _, c := range ends {
		messages := logMessages(t)
		got := make(chan error)
		go func() {
			_, err := messages.Next(t.Context())
			got <- err
		}()
		if c.end == nil {
			messages.Close()
		} else {
			c.end(t)
		}
		if err := <-got; !errors.Is(err, io.EOF) {
			t.Errorf("%s: the waiting Next returned %v, not io.EOF", c.name, err)
		}
	}
}

func TestADoneContextLosesNoMessage(t *testing.T) {
	synchronousLogs(t)
	messages := logMessages(t)
	ctx, cancel := context.WithCancel(t.Context())
	cancel()
	if _, err := messages.Next(ctx); !errors.Is(err, context.Canceled) {
		t.Fatalf("Next returned %v, not the context's error", err)
	}
	openCache(t, corruptCache(t))
	mln.LoggingClearCallback()
	want := []mln.LogSeverity{mln.LogSeverityError, mln.LogSeverityWarning}
	if got := databaseSeverities(rest(t, messages)); !slices.Equal(got, want) {
		t.Fatalf("the database's messages are %v, not %v", got, want)
	}
}

func TestClosingAReplacedStreamKeepsItsReplacement(t *testing.T) {
	synchronousLogs(t)
	first := logMessages(t)
	second := logMessages(t)
	first.Close()
	openCache(t, corruptCache(t))
	mln.LoggingClearCallback()
	if got := databaseSeverities(rest(t, second)); len(got) == 0 {
		t.Fatal("the replacement received no message about the database")
	}
}

func TestAStreamThatNobodyReadsDropsItsOldestMessages(t *testing.T) {
	synchronousLogs(t)
	// The messages of one cache, which each later cache logs again.
	one := logMessages(t)
	openCache(t, corruptCache(t))
	mln.LoggingClearCallback()
	last := rest(t, one)
	if len(last) == 0 {
		t.Fatal("opening a corrupt cache logged nothing")
	}

	messages := logMessages(t)
	// A stream of log messages holds 1024.
	const capacity = 1024
	opens := capacity/len(last) + 2
	path := corruptCache(t)
	for range opens {
		writeCorruptCache(t, path)
		openCache(t, path)
	}
	mln.LoggingClearCallback()
	received := rest(t, messages)
	if len(received) != capacity {
		t.Fatalf("the stream holds %d messages, not %d", len(received), capacity)
	}
	if dropped := messages.Dropped(); dropped != uint64(opens*len(last)-capacity) {
		t.Errorf("the stream dropped %d messages, not %d", dropped, opens*len(last)-capacity)
	}
	// The newest messages stay, in order.
	if !slices.EqualFunc(received[len(received)-len(last):], last, sameMessage) {
		t.Errorf("the last messages are %+v, not %+v", received[len(received)-len(last):], last)
	}
}

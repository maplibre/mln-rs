package mln

import (
	"context"
	"errors"
	"io"
	"slices"
	"testing"
)

// drain returns the items of stream until it ends, and the error that it
// ends with first, if any.
func drain(t *testing.T, stream *Stream[int]) ([]int, error) {
	t.Helper()
	var items []int
	var failure error
	for {
		item, err := stream.Next(t.Context())
		if errors.Is(err, io.EOF) {
			return items, failure
		}
		if err != nil {
			if failure != nil {
				t.Fatalf("a second error after %v: %v", failure, err)
			}
			failure = err
			continue
		}
		items = append(items, item)
	}
}

func TestAFullStreamDropsOrFailsAsItsOverflowSays(t *testing.T) {
	cases := []struct {
		name      string
		overflow  overflow
		items     []int
		discarded []int
		err       error
	}{
		{"drop oldest", dropOldest, []int{3, 4}, []int{1, 2}, nil},
		{"drop newest", dropNewest, []int{1, 2}, []int{3, 4}, nil},
		// The item that overflows is dropped, and those after the end are
		// discarded without counting.
		{"fail", failOnOverflow, []int{1, 2}, []int{3, 4}, ErrStreamOverflow},
	}
	for _, c := range cases {
		var discarded []int
		stream, sink := newStream(2, c.overflow, func(item int) { discarded = append(discarded, item) })
		for item := 1; item <= 4; item++ {
			sink.push(item)
		}
		sink.released()
		items, err := drain(t, stream)
		if !slices.Equal(items, c.items) || !errors.Is(err, c.err) || !slices.Equal(discarded, c.discarded) {
			t.Errorf("%s: the stream gave %v and %v, and discarded %v", c.name, items, err, discarded)
		}
		wantDropped := uint64(2)
		if c.overflow == failOnOverflow {
			wantDropped = 1
		}
		if got := stream.Dropped(); got != wantDropped {
			t.Errorf("%s: the stream dropped %d, not %d", c.name, got, wantDropped)
		}
	}
}

func TestAnOverflowIsAFailure(t *testing.T) {
	if !errors.Is(ErrStreamOverflow, ErrFailed) {
		t.Fatal("ErrStreamOverflow isn't a kind of ErrFailed")
	}
}

func TestClosingAStreamDiscardsItsItemsAndRevokesARegistrationThatTheLibraryKeeps(t *testing.T) {
	cases := []struct {
		name string
		// end is what ends the stream before it closes, if anything.
		end       func(*Stream[int])
		revoke    bool
		discarded []int
	}{
		{"open", func(*Stream[int]) {}, true, []int{1, 3}},
		{"released by the library", func(s *Stream[int]) { s.sink.released() }, false, []int{1, 3}},
		{"refused by the library", func(s *Stream[int]) { s.cancel(errorOf(ErrInvalidArgument, "")) }, false, []int{1, 3}},
		{"abandoned by its context", func(s *Stream[int]) { s.cancel(context.Canceled) }, true, []int{1, 3}},
		// A stream that ends itself leaves the library's registration.
		{"overflowed", func(s *Stream[int]) { s.sink.push(2) }, true, []int{2, 1, 3}},
		{"failed on an item", func(s *Stream[int]) { s.sink.fail(errorOf(ErrFailed, "")) }, true, []int{1, 3}},
	}
	for _, c := range cases {
		var discarded []int
		revoked := 0
		stream, sink := newStream(1, failOnOverflow, func(item int) { discarded = append(discarded, item) })
		stream.setRevoke(func() { revoked++ })
		sink.push(1)
		c.end(stream)
		stream.Close()
		stream.Close()
		sink.push(3)
		if _, err := stream.Next(t.Context()); !errors.Is(err, io.EOF) {
			t.Errorf("%s: a closed stream's Next returned %v, not io.EOF", c.name, err)
		}
		if !slices.Equal(discarded, c.discarded) {
			t.Errorf("%s: the stream discarded %v, not %v", c.name, discarded, c.discarded)
		}
		if want := map[bool]int{true: 1, false: 0}[c.revoke]; revoked != want {
			t.Errorf("%s: the stream revoked its registration %d times, not %d", c.name, revoked, want)
		}
	}
}

func TestAWaitingConsumerWakesForTheNextItemOrTheEnd(t *testing.T) {
	cases := []struct {
		name string
		send func(*streamSink[int])
		want error
	}{
		{"an item", func(s *streamSink[int]) { s.push(1) }, nil},
		{"the end", (*streamSink[int]).released, io.EOF},
		{"a failure", func(s *streamSink[int]) { s.fail(errorOf(ErrFailed, "")) }, ErrFailed},
	}
	for _, c := range cases {
		stream, sink := newStream[int](4, dropNewest, nil)
		got := make(chan error)
		go func() {
			_, err := stream.Next(t.Context())
			got <- err
		}()
		c.send(sink)
		if err := <-got; !errors.Is(err, c.want) {
			t.Errorf("%s: Next returned %v, not %v", c.name, err, c.want)
		}
	}
}

func TestEveryWaitingConsumerWakesForItsItemOrTheEnd(t *testing.T) {
	const consumers = 4
	stream, sink := newStream[int](consumers, dropNewest, nil)
	got := make(chan error)
	for range consumers * 2 {
		go func() {
			_, err := stream.Next(t.Context())
			got <- err
		}()
	}
	for item := range consumers {
		sink.push(item)
	}
	sink.released()
	var items, ends int
	for range consumers * 2 {
		switch err := <-got; {
		case err == nil:
			items++
		case errors.Is(err, io.EOF):
			ends++
		default:
			t.Fatalf("Next returned %v", err)
		}
	}
	if items != consumers || ends != consumers {
		t.Fatalf("the consumers took %d items and %d ends, not %d of each", items, ends, consumers)
	}
}

func TestADoneContextEndsTheWaitAndLosesNoItem(t *testing.T) {
	stream, sink := newStream[int](4, dropNewest, nil)
	ctx, cancel := context.WithCancel(t.Context())
	cancel()
	if _, err := stream.Next(ctx); !errors.Is(err, context.Canceled) {
		t.Fatalf("Next returned %v, not the context's error", err)
	}
	sink.push(1)
	sink.released()
	if items, err := drain(t, stream); !slices.Equal(items, []int{1}) || err != nil {
		t.Fatalf("the stream gave %v and %v after the wait", items, err)
	}
}

func TestAllYieldsTheItemsAndTheErrorThatEndsThem(t *testing.T) {
	stream, sink := newStream[int](4, dropNewest, nil)
	sink.push(1)
	sink.push(2)
	sink.fail(errorOf(ErrFailed, "no more"))
	var items []int
	var failure error
	for item, err := range stream.All(t.Context()) {
		if err != nil {
			failure = err
			continue
		}
		items = append(items, item)
	}
	if !slices.Equal(items, []int{1, 2}) || !errors.Is(failure, ErrFailed) {
		t.Fatalf("All yielded %v and %v", items, failure)
	}
}

package mln

import (
	"context"
	"errors"
	"io"
	"iter"
	"runtime"
	"sync"
)

// overflow is what a full stream does with another item.
type overflow int

const (
	// dropOldest drops the oldest waiting item to make room.
	dropOldest overflow = iota
	// dropNewest drops the new item.
	dropNewest
	// failOnOverflow ends the stream with ErrStreamOverflow after the items
	// that wait.
	failOnOverflow
)

// Stream is the items that the library delivers from its threads, such as
// log messages or requests for resources, which wait in the stream until
// [Stream.Next] or [Stream.All] takes them. The function that returns a
// stream says how many items wait at most, and what a full stream does.
//
// A stream ends once the library delivers no more items, such as when a
// later call replaces its registration, or once [Stream.Close] closes it.
// A stream that becomes unreachable is closed. Its methods are safe to call
// from several goroutines at once: each item goes to one of the goroutines
// that wait in [Stream.Next], and the end to all of them.
type Stream[T any] struct {
	sink    *streamSink[T]
	cleanup runtime.Cleanup
}

// streamSink is a stream's side that the library's threads deliver to: the
// user data of the stream's registration.
type streamSink[T any] struct {
	mu       sync.Mutex
	items    []T
	capacity int
	overflow overflow
	// discard releases what an item holds, such as a request that the
	// stream drops, so that the library answers it.
	discard func(T)
	// changed, once a consumer waits, is closed by the next change of the
	// stream's state, which wakes every consumer that waits.
	changed chan struct{}
	// ended is set once the library delivers no more items, or the stream
	// failed.
	ended bool
	// closed is set once the stream's consumer closed it.
	closed bool
	// err is the error that the stream ends with after its items.
	err     error
	dropped uint64
	// revoke ends the registration, until the library releases it.
	revoke func()
}

// newStream returns a stream of items and the sink that the library
// delivers them to, which holds capacity items at most, drops or fails as
// overflow says when full, and calls discard, if it isn't nil, with each
// item that it drops.
func newStream[T any](capacity int, overflow overflow, discard func(T)) (*Stream[T], *streamSink[T]) {
	sink := &streamSink[T]{capacity: capacity, overflow: overflow, discard: discard}
	stream := &Stream[T]{sink: sink}
	stream.cleanup = runtime.AddCleanup(stream, (*streamSink[T]).close, sink)
	return stream, sink
}

// Next returns the next item, once one waits. It returns [io.EOF] once the
// stream has ended and has no more items, the error that ended it before
// that, such as [ErrStreamOverflow], or ctx's error once ctx is done first.
func (s *Stream[T]) Next(ctx context.Context) (T, error) {
	defer runtime.KeepAlive(s)
	sink := s.sink
	for {
		sink.mu.Lock()
		if len(sink.items) > 0 {
			item := sink.items[0]
			var zero T
			sink.items[0] = zero
			sink.items = sink.items[1:]
			sink.mu.Unlock()
			return item, nil
		}
		if sink.ended || sink.closed {
			err := sink.err
			sink.err = nil
			sink.mu.Unlock()
			if err == nil {
				err = io.EOF
			}
			var zero T
			return zero, err
		}
		if sink.changed == nil {
			sink.changed = make(chan struct{})
		}
		changed := sink.changed
		sink.mu.Unlock()
		select {
		case <-changed:
		case <-ctx.Done():
			var zero T
			return zero, ctx.Err()
		}
	}
}

// All returns an iterator over the stream's items with a nil error, until
// the stream ends, or ctx is done, which it yields the error of last. A
// stream's end without an error, [io.EOF], ends the iteration without one.
func (s *Stream[T]) All(ctx context.Context) iter.Seq2[T, error] {
	return func(yield func(T, error) bool) {
		for {
			item, err := s.Next(ctx)
			if errors.Is(err, io.EOF) {
				return
			}
			if !yield(item, err) || err != nil {
				return
			}
		}
	}
}

// Dropped returns how many items the stream has dropped because it was
// full.
func (s *Stream[T]) Dropped() uint64 {
	s.sink.mu.Lock()
	defer s.sink.mu.Unlock()
	return s.sink.dropped
}

// Close ends the stream: it drops the items that wait and those that come
// after, and the error that would end it, and ends the registration that
// delivers them unless the library released it first. Next then returns
// io.EOF. Closing a closed stream does nothing.
func (s *Stream[T]) Close() {
	s.cleanup.Stop()
	s.sink.close()
}

// setRevoke makes revoke end the stream's registration once the stream's
// consumer closes it.
func (s *Stream[T]) setRevoke(revoke func()) {
	s.sink.mu.Lock()
	defer s.sink.mu.Unlock()
	s.sink.revoke = revoke
}

// cancel ends a stream whose registration's command failed with err: one
// that the library rejected has no registration to end, and one that ctx
// stopped the wait for is ended.
func (s *Stream[T]) cancel(err error) {
	if !errors.Is(err, context.Canceled) && !errors.Is(err, context.DeadlineExceeded) {
		s.sink.mu.Lock()
		s.sink.revoke = nil
		s.sink.mu.Unlock()
	}
	s.Close()
}

// push adds item, which the library delivers, or drops it when the stream
// is full and drops new items, or has ended.
func (s *streamSink[T]) push(item T) {
	s.mu.Lock()
	if s.ended || s.closed {
		s.mu.Unlock()
		s.drop(item)
		return
	}
	var dropped []T
	if len(s.items) >= s.capacity {
		switch s.overflow {
		case dropOldest:
			dropped = append(dropped, s.items[0])
			s.items = append(s.items[1:], item)
			s.dropped++
		case dropNewest:
			dropped = append(dropped, item)
			s.dropped++
		case failOnOverflow:
			dropped = append(dropped, item)
			s.dropped++
			s.ended = true
			s.err = ErrStreamOverflow
		}
	} else {
		s.items = append(s.items, item)
	}
	s.signal()
	s.mu.Unlock()
	for _, item := range dropped {
		s.drop(item)
	}
}

// fail ends the stream with err after the items that wait, such as when an
// item can't be decoded.
func (s *streamSink[T]) fail(err error) {
	s.mu.Lock()
	if !s.ended {
		s.ended = true
		s.err = err
	}
	s.signal()
	s.mu.Unlock()
}

// released ends the stream once the library has released its
// registration: no more items come.
func (s *streamSink[T]) released() {
	s.mu.Lock()
	s.ended = true
	s.revoke = nil
	s.signal()
	s.mu.Unlock()
}

// close drops the items that wait, and ends the registration unless the
// library released it. A stream that ended itself, as on an overflow, still
// has a registration to end.
func (s *streamSink[T]) close() {
	s.mu.Lock()
	if s.closed {
		s.mu.Unlock()
		return
	}
	s.closed = true
	items := s.items
	s.items = nil
	s.err = nil
	revoke := s.revoke
	s.revoke = nil
	s.signal()
	s.mu.Unlock()
	for _, item := range items {
		s.drop(item)
	}
	if revoke != nil {
		revoke()
	}
}

func (s *streamSink[T]) drop(item T) {
	if s.discard != nil {
		s.discard(item)
	}
}

// signal wakes the consumers that wait. The caller holds s.mu.
func (s *streamSink[T]) signal() {
	if s.changed != nil {
		close(s.changed)
		s.changed = nil
	}
}

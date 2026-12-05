package mln

import "testing"

func TestAWakeSignalsItsChannelWithoutBlocking(t *testing.T) {
	cases := []struct {
		name     string
		capacity int
		signals  int
	}{
		// Wakes that come while one waits fold into it.
		{"a channel with room for one", 1, 1},
		// A wake that nobody waits for is dropped, and never blocks the
		// library's thread.
		{"a channel that nobody reads", 0, 0},
	}
	for _, c := range cases {
		channel := make(chan struct{}, c.capacity)
		a := new(arena)
		raw := wakeToC(a, channel)
		a.keep()
		a.free()
		for range 3 {
			mlnGoWake(raw.user_data)
		}
		if len(channel) != c.signals {
			t.Errorf("%s: the channel holds %d signals, not %d", c.name, len(channel), c.signals)
		}
		releaseUserData(raw.user_data)
	}
}

func TestANilChannelTurnsAWakeOff(t *testing.T) {
	a := new(arena)
	defer a.free()
	if raw := wakeToC(a, nil); raw.callback != nil || raw.user_data != nil {
		t.Fatalf("the wake of a nil channel is %+v", raw)
	}
}

// releaseCounter is user data that counts its releases.
type releaseCounter struct{ count int }

func (r *releaseCounter) released() { r.count++ }

func TestAFailedCallReleasesTheUserDataThatItGave(t *testing.T) {
	for _, succeeded := range []bool{true, false} {
		counter := &releaseCounter{}
		a := new(arena)
		userData := a.give(newUserData(counter))
		if succeeded {
			a.keep()
		}
		a.free()
		want := 0
		if !succeeded {
			want = 1
		}
		if counter.count != want {
			t.Errorf("a call that succeeded (%v) released its user data %d times", succeeded, counter.count)
		}
		if succeeded {
			releaseUserData(userData)
		}
	}
}

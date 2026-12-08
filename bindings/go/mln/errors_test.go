package mln_test

import (
	"encoding/json"
	"errors"
	"testing"

	"github.com/maplibre/mln-rs/bindings/go/mln"
)

// kinds is every kind of failure.
var kinds = []error{
	mln.ErrInvalidArgument, mln.ErrInvalidState, mln.ErrWrongThread, mln.ErrUnsupported, mln.ErrFailed,
	mln.ErrCancelled, mln.ErrBusy, mln.ErrTargetLost, mln.ErrNotFound, mln.ErrAlreadyExists,
}

func TestAFailureIsAnErrorOfItsKindAndNoOther(t *testing.T) {
	ctx := t.Context()
	cases := []struct {
		name string
		kind error
		fail func(t *testing.T) error
	}{
		{"a bad expression", mln.ErrInvalidArgument, func(*testing.T) error {
			_, err := mln.NewStyleExpression(json.RawMessage(`["no-such-operator"]`), mln.StyleExpressionOptions{})
			return err
		}},
		{"a released runtime's release", mln.ErrInvalidState, func(t *testing.T) error {
			rt, err := mln.NewRuntime(mln.RuntimeOptions{})
			if err != nil {
				t.Fatalf("NewRuntime: %v", err)
			}
			if err := rt.Release(ctx); err != nil {
				t.Fatalf("Release: %v", err)
			}
			return rt.Release(ctx)
		}},
		{"a style's missing source", mln.ErrNotFound, func(t *testing.T) error {
			_, m := newMap(t, redStyle, mln.MapModeStatic)
			_, err := m.RemoveStyleSource(ctx, "missing")
			return err
		}},
		{"a source type's second registration", mln.ErrAlreadyExists, func(t *testing.T) error {
			builder := mln.NewRegistryBuilder()
			defer builder.Close()
			options := mln.PluginSourceTypeOptions{Name: "test.go-errors", Kind: mln.PluginSourceKindOptionsRaster{}}
			first, err := builder.TileRequests(options)
			if err != nil {
				t.Fatalf("TileRequests: %v", err)
			}
			defer first.Close()
			_, err = builder.TileRequests(options)
			return err
		}},
	}
	for _, c := range cases {
		err := c.fail(t)
		var failure *mln.Error
		if !errors.As(err, &failure) || !errors.Is(failure.Kind, c.kind) || failure.Message == "" {
			t.Errorf("%s: the error %#v isn't an *Error of %v with a message", c.name, err, c.kind)
			continue
		}
		for _, kind := range kinds {
			if is := errors.Is(err, kind); is != errors.Is(kind, c.kind) {
				t.Errorf("%s: errors.Is(%v, %v) is %v", c.name, err, kind, is)
			}
		}
	}
}

func TestAKindIsTheStandardLibrarysErrorOfTheSameMeaning(t *testing.T) {
	if !errors.Is(mln.ErrUnsupported, errors.ErrUnsupported) {
		t.Fatal("ErrUnsupported isn't errors.ErrUnsupported")
	}
}

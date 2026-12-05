package mln

// Error is a failure that the library reports: its kind, which [errors.Is]
// matches against the Err values such as [ErrInvalidArgument], and the
// library's message. [errors.As] finds it in an error that wraps it.
type Error struct {
	// Kind is the Err value of the failure's kind.
	Kind error
	// Message is the library's explanation, which may be empty.
	Message string
}

func (e *Error) Error() string {
	if e.Message == "" {
		return e.Kind.Error()
	}
	return e.Kind.Error() + ": " + e.Message
}

// Unwrap returns the failure's kind, so that errors.Is(err, ErrX) holds for
// an error of kind X.
func (e *Error) Unwrap() error { return e.Kind }

// errorKind is an Err value: a kind of failure, which is also the error of
// the standard library that means the same where there is one, such as
// [errors.ErrUnsupported].
type errorKind struct {
	text string
	base error
}

func (k *errorKind) Error() string { return "mln: " + k.text }

func (k *errorKind) Unwrap() error { return k.base }

// ErrStreamOverflow ends a [Stream] that fills up and can't drop an item,
// after the items that wait: its consumer fell behind, and missed what
// followed. It is a failure, so errors.Is(err, ErrFailed) holds too.
var ErrStreamOverflow error = &errorKind{text: "stream overflowed", base: ErrFailed}

// errorOf returns the failure of kind with message.
func errorOf(kind error, message string) error {
	return &Error{Kind: kind, Message: message}
}

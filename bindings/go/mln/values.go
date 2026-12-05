package mln

// WebObject is a JavaScript object of the web build of the library, such as
// a canvas, by the handle that the web build gives it. The native library
// that this package links has none, so a WebObject is 0 here.
type WebObject uint32

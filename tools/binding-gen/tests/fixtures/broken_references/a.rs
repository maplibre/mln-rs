//! Broken references.

/// A point.
#[ffi::record]
pub struct Point {
    pub x: f64,
}

/// A thing, unlike [`Nowhere`].
#[ffi::record]
pub struct Thing {
    pub missing: Missing,
}

/// Flags of a record.
#[ffi::flags(of = Point, constants(ALL = [X]))]
pub struct Points(u32);

/// A severity.
#[ffi::enumeration]
#[repr(u32)]
pub enum Severity {
    Info = 1,
}

/// Flags that name a value the enum lacks.
#[ffi::flags(of = Severity, constants(ALL = [Info, Debug]))]
pub struct Severities(u32);

/// Moves a point.
#[ffi::export]
pub fn move_point(point: Padding) {}

/// Options whose point has no bit.
#[ffi::options]
pub struct Settings {
    pub point: Option<Point>,
}

/// A kind, or none.
#[ffi::enumeration]
#[repr(u32)]
pub enum Kind {
    None = 0,
    Some = 1,
}

/// Kinds, each the bit of its value less one.
#[ffi::flags(of = Kind, offset = 1, constants(ANY = [None, Some]))]
pub struct Kinds(u32);

/// Space, only as a field.
#[ffi::options(unsized)]
pub struct Padding {
    pub top: f64,
}

/// Options that hold sized options.
#[ffi::options]
pub struct Nested {
    pub settings: Settings,
}

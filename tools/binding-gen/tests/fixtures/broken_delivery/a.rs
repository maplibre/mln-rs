//! The module.

/// A log message.
#[ffi::record]
pub struct LogMessage {
    pub code: i64,
}

/// A mode.
#[ffi::enumeration]
#[repr(u32)]
pub enum Mode {
    On = 1,
}

/// Receives a log message, whose queued calls would take a record's name.
#[ffi::callback(stream(capacity = 1, overflow = drop_newest, item = LogMessage))]
pub trait LogCallback: Send + Sync {
    fn log(&self, code: i64);
}

/// Receives a code, whose queued calls would take another stream's name.
#[ffi::callback(stream(capacity = 1, overflow = drop_newest, item = CodeMessage))]
pub trait CodeCallback: Send + Sync {
    fn code(&self, code: i64);
}

/// Receives another code.
#[ffi::callback(stream(capacity = 1, overflow = drop_newest, item = CodeMessage))]
pub trait OtherCodeCallback: Send + Sync {
    fn code(&self, code: i64);
}

/// Picks a mode, with an enum for its rules.
#[ffi::callback(synchronous, rules = Mode)]
pub trait ModePicker: Send + Sync {
    fn pick(&self) -> Mode;
}

/// A code handler, which a function of a parameter would revoke.
#[ffi::registration(revoke = set_code_handler)]
pub struct CodeHandler {
    pub callback: Box<dyn CodeCallback>,
    pub mode: Mode,
}

/// Sends codes to a handler, as `handler` says.
#[ffi::export]
pub fn set_code_handler(handler: CodeHandler) {}

/// Returns a code, or null.
#[ffi::export]
pub fn code() -> i64 {}

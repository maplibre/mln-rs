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

/// Receives a log message, whose calls have more than its item's fields.
#[ffi::callback(stream(capacity = 1, overflow = drop_newest, item = LogMessage))]
pub trait LogCallback: Send + Sync {
    fn log(&self, code: i64, text: &str);
}

/// Receives a code, whose stream yields no record of the surface.
#[ffi::callback(stream(capacity = 1, overflow = drop_newest, item = CodeMessage))]
pub trait CodeCallback: Send + Sync {
    fn code(&self, code: i64);
}

/// Receives codes in batches, of no list.
#[ffi::callback(stream(capacity = 1, overflow = fail, item = LogMessage, batch))]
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

/// Sends codes to a handler, as `handler` says, without naming its stream.
#[ffi::export]
pub fn set_code_handler(handler: CodeHandler) {}

/// Returns a code, or null.
#[ffi::export]
pub fn code() -> i64 {}

/// Forgets the codes, which no stream yields.
#[ffi::export]
#[ffi(stream = "codes")]
pub fn clear_codes() {}

/// Limits for a [`Limiter`].
#[ffi::record]
pub struct Limits {
    pub queue: u32,
    pub mode: Mode,
}

/// Limits a code, with rules that name members of a registration.
#[ffi::callback(synchronous, rules = Limits)]
pub trait Limiter: Send + Sync {
    fn limit(&self, code: i64) -> bool;
}

/// A limiter, for [`set_limiter`].
#[ffi::registration]
pub struct LimiterHandler {
    pub callback: Box<dyn Limiter>,
    pub mode: Mode,
}

/// Limits codes.
#[ffi::export]
pub fn set_limiter(limiter: LimiterHandler) {}

/// A limiter or none, though its rules stand in for none.
#[ffi::registration]
pub struct OptionalLimiter {
    pub callback: Option<Box<dyn Limiter>>,
}

/// Limits codes, or stops.
#[ffi::export]
pub fn set_optional_limiter(limiter: OptionalLimiter) {}

/// Picks a code, without rules.
#[ffi::callback(synchronous)]
pub trait CodePicker: Send + Sync {
    fn pick(&self) -> i64;
}

/// A code picker, for [`set_code_picker`].
#[ffi::registration]
pub struct CodePicking {
    pub callback: Box<dyn CodePicker>,
}

/// Picks codes, which a host without its own code on a library thread can't.
#[ffi::export]
pub fn set_code_picker(picking: CodePicking) {}

/// A record that holds a registration.
#[ffi::record]
pub struct Pickers {
    pub picking: Option<CodePicking>,
}

/// A record with a wake.
#[ffi::record]
pub struct Watcher {
    pub wake: Wake,
}

/// Watches codes with `wake`.
#[ffi::export]
pub fn watch(wake: Wake) {}

/// Receives a mode.
#[ffi::callback(stream(capacity = 1, overflow = drop_newest, item = ModeMessage))]
pub trait ModeCallback: Send + Sync {
    fn mode(&self, mode: Mode);
}

/// A mode, as a stream yields it.
#[ffi::record]
pub struct ModeMessage {
    pub mode: Mode,
}

/// A mode handler, which a command revokes.
#[ffi::registration(revoke = clear_mode_handler)]
pub struct ModeHandler {
    pub callback: Box<dyn ModeCallback>,
}

/// Sends modes to a handler, at once rather than in order with its revocation.
#[ffi::export]
#[ffi(stream = "modes")]
pub fn set_mode_handler(handler: ModeHandler) -> Result<(), Error> {}

/// Stops sending modes.
#[ffi::export]
#[ffi(execution = command)]
pub fn clear_mode_handler() -> Result<Completion<()>, Error> {}

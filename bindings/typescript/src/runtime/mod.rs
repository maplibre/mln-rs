//! The mechanics that the generated code shares, over each host's backend.
//!
//! The generated adapter (`crate::generated`) and these modules are written
//! against [`Cx`] and [`Value`], which each host's backend implements:
//! `napi` for Node-API's hosts, and `web` for a browser's, through
//! wasm-bindgen. A call from JavaScript runs on its environment's thread,
//! and calls into the library there ([`call`]); what the library hands back
//! later, a completion's result or a stream's or wake's wake, goes through
//! the environment's dispatcher, which runs it on that thread once the call
//! that's running there returns. Values cross by copy.
//!
//! - [`completion`]: a completion as a promise.
//! - [`stream`]: a stream callback's calls as an async iterator.
//! - [`object`]: an object's handle, and the one JavaScript object of each.
//! - [`value`]: the binding vocabulary's values in JavaScript's types.
//! - [`wake`]: the wakes that a host takes from the library, as an async iterator.
//! - [`testing`]: what the binding's own tests call.

pub(crate) mod completion;
#[cfg(not(target_family = "wasm"))]
pub(crate) mod napi;
pub(crate) mod object;
pub(crate) mod stream;
pub(crate) mod testing;
pub(crate) mod value;
pub(crate) mod wake;
#[cfg(target_family = "wasm")]
pub(crate) mod web;

use core::fmt;

use mln_style::error::Error;

pub(crate) use self::backend::{Cx, Deferred, JsResult, Poster, Ref, Throw, Value};
#[cfg(not(target_family = "wasm"))]
use self::napi as backend;
#[cfg(target_family = "wasm")]
use self::web as backend;

/// A function of the native table.
pub(crate) type Function = fn(&mut Cx, &Args) -> JsResult<Value>;

/// A function of the native table, by its name there.
pub(crate) type Export = (&'static str, Function);

/// The runtime's own functions of the native table, which the package's
/// TypeScript runtime calls.
pub(crate) const FUNCTIONS: &[Export] = &[
    ("init", init),
    ("objectIsLive", object::is_live),
    ("objectClose", object::close),
    ("streamNext", stream::next),
    ("streamReturn", stream::close),
    ("streamDropped", stream::dropped),
    ("wakeCreate", wake::create),
    ("testingStream", testing::stream),
    ("testingRegistered", testing::registered),
    ("testingWake", testing::wake),
    ("testingReady", testing::ready),
    ("testingFailed", testing::failed),
    ("serveTileWorker", backend::serve_tile_worker),
    ("setPluginBridge", backend::set_plugin_bridge),
    ("pluginHostCall", backend::plugin_host_call),
    ("pluginHostCommit", backend::plugin_host_commit),
];

/// A call's arguments, which are `undefined` past the last that the caller
/// gave.
pub(crate) struct Args {
    values: Vec<Value>,
    undefined: Value,
}

impl Args {
    pub(crate) fn new(values: Vec<Value>, undefined: Value) -> Self {
        Self { values, undefined }
    }

    /// The argument at `index`.
    pub(crate) fn get(&self, index: usize) -> Value {
        self.values.get(index).copied().unwrap_or(self.undefined)
    }
}

/// `init(create, MapLibreError)`: the package's hooks, which make instances
/// of its classes and its errors.
fn init(cx: &mut Cx, args: &Args) -> JsResult<Value> {
    cx.init(args.get(0), args.get(1))?;
    cx.undefined()
}

/// Calls the library, and throws its error, or a panic in it as
/// [`Error::failed`], as the `MapLibreError` of its kind.
pub(crate) fn call<T>(cx: &mut Cx, work: impl FnOnce() -> Result<T, Error>) -> JsResult<T> {
    mln_ffi_runtime::logging::install();
    mln_engine::exec::panic::catch(work)
        .unwrap_or_else(|message| Err(mln_ffi_runtime::panicked(&message)))
        .map_err(|error| throw(cx, error))
}

/// The `MapLibreError` of `error`, to throw.
#[expect(clippy::needless_pass_by_value, reason = "an error ends where it's thrown")]
pub(crate) fn throw(cx: &mut Cx, error: Error) -> Throw {
    cx.library_error(crate::generated::errors::kind_name(error.kind), &error.message)
}

/// What `typeof` says of a value, as the conversions tell them apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Undefined,
    Null,
    Boolean,
    Number,
    String,
    Symbol,
    Object,
    Function,
    BigInt,
    Other,
}

/// How an error names the value that it is about: an argument, or a field or
/// item within one, as `camera.center.latitude` or `textures[2]`.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Name<'a> {
    Arg(&'a str),
    Field(&'a Name<'a>, &'a str),
    Item(&'a Name<'a>, usize),
}

impl Name<'_> {
    /// The name of the field `field` of this value.
    pub(crate) fn field<'a>(&'a self, field: &'a str) -> Name<'a> {
        Name::Field(self, field)
    }
}

impl fmt::Display for Name<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Name::Arg(name) => f.write_str(name),
            Name::Field(owner, field) => write!(f, "{owner}.{field}"),
            Name::Item(list, index) => write!(f, "{list}[{index}]"),
        }
    }
}

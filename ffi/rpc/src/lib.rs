//! RPCs between the renderer, applications and independently compiled plugins.
//! The transport lends two slices for one call. The first holds a single
//! `mln_wire` value. The second carries bulk data such as pixels or vertices.

#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg_attr(not(test), warn(clippy::unreachable, clippy::print_stdout, clippy::print_stderr))]

#[cfg(feature = "application")]
pub mod api;
#[cfg(feature = "plugin")]
pub mod plugin;
pub mod raw;
pub mod schema;
mod scratch;
pub mod types;

use core::fmt;

use mln_wire::Wire;
pub use scratch::{ReplyBytes, ScratchBuf};

/// A service opcode paired with its wire request and reply types.
/// Transport-specific buffers and callbacks are passed separately.
pub struct Procedure<Op, Input, Output> {
    opcode: Op,
    signature: core::marker::PhantomData<fn(Input) -> Output>,
}

impl<Op: Copy, Input, Output> Copy for Procedure<Op, Input, Output> {}
impl<Op: Copy, Input, Output> Clone for Procedure<Op, Input, Output> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<Op: Copy, Input, Output> Procedure<Op, Input, Output> {
    pub const fn opcode(self) -> Op {
        self.opcode
    }

    #[cfg(feature = "plugin")]
    pub(crate) const fn new(opcode: Op) -> Self {
        Self { opcode, signature: core::marker::PhantomData }
    }
}

#[expect(clippy::unused_self, reason = "the procedure selects the request type in both directions")]
impl<Op: Copy, Input: Wire, Output> Procedure<Op, Input, Output> {
    pub fn request(self, input: &Input) -> Result<ScratchBuf, AbiError> {
        let mut buf = ScratchBuf::take();
        encode_wire_into(input, buf.vec_mut())?;
        Ok(buf)
    }

    pub fn decode(self, request: &[u8]) -> Result<Input, AbiError> {
        decode_wire(request)
    }
}

/// A synchronous borrow, valid only until dispatch returns. Opcode spaces
/// belong to each service and the receiver is zero for a free function.
#[derive(Clone, Copy, Debug)]
pub struct Call<'a> {
    pub opcode: u32,
    pub handle: u64,
    pub request: &'a [u8],
    pub payload: &'a [u8],
}

impl Call<'_> {
    /// Decodes a call that takes no bulk input.
    pub fn input<T: Wire>(&self) -> Result<T, AbiError> {
        if !self.payload.is_empty() {
            return Err(AbiError::InvalidValue("unexpected bulk input"));
        }
        decode_wire(self.request)
    }
}

/// Protocol encoding/decoding error across an RPC boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AbiError {
    WireEncode(String),
    WireDecode(&'static str),
    InvalidPodLength { expected: usize, actual: usize },
    InvalidPayloadStride { stride: usize, actual: usize },
    Unsupported(&'static str),
    InvalidValue(&'static str),
}

impl fmt::Display for AbiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WireEncode(msg) => write!(f, "wire encode failed: {msg}"),
            Self::WireDecode(msg) => write!(f, "wire decode failed: {msg}"),
            Self::InvalidPodLength { expected, actual } => {
                write!(f, "invalid POD buffer length: expected {expected}, got {actual}")
            }
            Self::InvalidPayloadStride { stride, actual } => {
                write!(f, "invalid payload length {actual}: not a multiple of stride {stride}")
            }
            Self::Unsupported(feature) => write!(f, "unsupported feature {feature}"),
            Self::InvalidValue(msg) => write!(f, "invalid ABI value: {msg}"),
        }
    }
}

impl std::error::Error for AbiError {}

/// Encodes a `Wire` message to bytes.
pub fn encode_wire<T: Wire>(value: &T) -> Result<Vec<u8>, AbiError> {
    mln_wire::to_vec(value).map_err(AbiError::WireEncode)
}

/// Encodes a `Wire` message into `out`, clearing any previous contents while
/// retaining its heap capacity for reuse across calls.
pub fn encode_wire_into<T: Wire>(value: &T, out: &mut Vec<u8>) -> Result<(), AbiError> {
    // Share the buffer and error paths across message types on Wasm.
    let mut writer = begin_reply(out);
    value.write(&mut writer);
    finish_reply(writer, out)
}

#[cfg_attr(target_family = "wasm", inline(never))]
fn begin_reply(out: &mut Vec<u8>) -> mln_wire::Writer<'static> {
    out.clear();
    mln_wire::Writer::from_vec(core::mem::take(out))
}

#[cfg_attr(target_family = "wasm", inline(never))]
fn finish_reply(writer: mln_wire::Writer<'_>, out: &mut Vec<u8>) -> Result<(), AbiError> {
    *out = writer.finish().map_err(AbiError::WireEncode)?;
    Ok(())
}

/// Decodes a `Wire` message from bytes.
pub fn decode_wire<T: Wire>(bytes: &[u8]) -> Result<T, AbiError> {
    mln_wire::from_slice(bytes).map_err(|err| AbiError::WireDecode(err.message()))
}

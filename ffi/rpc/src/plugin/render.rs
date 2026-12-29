//! Ordered render commands. The message is a wire sequence of
//! (operation, receiver, request bytes, payload length). The sideband
//! concatenates the payloads in the same order.

use mln_wire::{Reader, Wire, Writer};

use crate::{AbiError, ScratchBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub enum RenderOp {
    Push,
    SetBlock,
    SetComposite,
    MeshSetTexture,
    MeshSetSampler,
    MeshSetPaint,
    MeshBindVertices,
    GroundHeightsApply,
    /// Acknowledge a tile's pending changes after the plugin takes them.
    TakeTileChanges,
}

/// The count fits a single wire byte, even when patched after appending.
const LIMIT: usize = 64;

pub struct RenderBatch {
    message: ScratchBuf,
    payload: ScratchBuf,
}

impl Default for RenderBatch {
    fn default() -> Self {
        Self { message: ScratchBuf::take(), payload: ScratchBuf::take() }
    }
}

impl RenderBatch {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.message.is_empty()
    }

    #[must_use]
    pub fn buffers(&self) -> (&[u8], &[u8]) {
        (&self.message, &self.payload)
    }

    #[must_use]
    pub fn into_buffers(self) -> (ScratchBuf, ScratchBuf) {
        (self.message, self.payload)
    }

    pub fn clear(&mut self) {
        self.message.vec_mut().clear();
        self.payload.vec_mut().clear();
    }

    /// Returns true when the sender should flush this batch. One large
    /// command may exceed the byte threshold and travels on its own.
    pub fn push(&mut self, op: RenderOp, handle: u64, request: &[u8], blocks: &[&[u8]]) -> Result<bool, AbiError> {
        let message = self.message.vec_mut();
        if message.is_empty() {
            message.push(0);
        }
        if usize::from(message[0]) >= LIMIT {
            return Err(AbiError::InvalidValue("render batch is full"));
        }
        let length = blocks
            .iter()
            .try_fold(0usize, |len, block| len.checked_add(block.len()))
            .ok_or(AbiError::InvalidValue("render payload too large"))?;
        let mut writer = Writer::from_vec(core::mem::take(message));
        op.write(&mut writer);
        handle.write(&mut writer);
        mln_wire::write_varint(&mut writer, request.len() as u64);
        writer.extend_from_slice(request);
        (length as u64).write(&mut writer);
        *message = writer.finish().map_err(AbiError::WireEncode)?;
        message[0] += 1;
        for block in blocks {
            self.payload.vec_mut().extend_from_slice(block);
        }
        Ok(usize::from(message[0]) == LIMIT || message.len() >= 64 * 1024 || self.payload.len() >= 64 * 1024)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct RenderCommand<'a> {
    pub op: RenderOp,
    pub handle: u64,
    pub request: &'a [u8],
    pub payload: &'a [u8],
}

/// Validate all framing before executing any command. A command error
/// stops execution, leaving earlier commands applied.
pub fn visit<'a, E: From<AbiError>>(
    message: &'a [u8],
    mut payload: &'a [u8],
    mut apply: impl FnMut(RenderCommand<'a>) -> Result<(), E>,
) -> Result<(), E> {
    let mut r = Reader::new(message);
    let count = r
        .length()
        .filter(|&n| (1..=LIMIT).contains(&n))
        .ok_or(AbiError::InvalidValue("invalid render command count"))?;
    let mut commands = [None; LIMIT];
    for entry in &mut commands[..count] {
        let header = (|| {
            let op = RenderOp::read(&mut r)?;
            let handle = u64::read(&mut r)?;
            let size = r.length()?;
            let request = r.take(size)?;
            let bytes = u64::read(&mut r)?;
            Some((op, handle, request, bytes))
        })();
        let Some((op, handle, request, bytes)) = header else {
            return Err(AbiError::WireDecode(r.error().message()).into());
        };
        let (block, rest) = usize::try_from(bytes)
            .ok()
            .and_then(|len| payload.split_at_checked(len))
            .ok_or(AbiError::InvalidValue("short render payload"))?;
        payload = rest;
        if !block.is_empty() && !matches!(op, RenderOp::Push | RenderOp::SetBlock | RenderOp::GroundHeightsApply) {
            return Err(AbiError::InvalidValue("unexpected render payload").into());
        }
        *entry = Some(RenderCommand { op, handle, request, payload: block });
    }
    if !r.rest().is_empty() || !payload.is_empty() {
        return Err(AbiError::InvalidValue("extra render command bytes").into());
    }
    for command in commands[..count].iter().flatten() {
        apply(*command)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn borrowed_commands_match_wire_and_preserve_order() {
        #[derive(Wire)]
        struct Command {
            op: RenderOp,
            handle: u64,
            request: Vec<u8>,
            size: u64,
        }
        let mut batch = RenderBatch::default();
        batch.push(RenderOp::MeshSetTexture, 17, b"bind", &[]).unwrap();
        batch.push(RenderOp::Push, 300, &[255], &[b"abc", b"de"]).unwrap();
        batch.push(RenderOp::SetBlock, 300, b"uniform", &[b"xyz"]).unwrap();
        let (message, payload) = batch.buffers();
        let commands = crate::decode_wire::<Vec<Command>>(message).unwrap();
        assert_eq!(commands[1].request, &[255]);
        assert_eq!(commands[1].size, 5);
        let mut seen = Vec::new();
        visit::<AbiError>(message, payload, |cmd| {
            seen.push((cmd.op, cmd.handle, cmd.payload));
            Ok(())
        })
        .unwrap();
        assert_eq!(
            seen,
            [
                (RenderOp::MeshSetTexture, 17, &b""[..]),
                (RenderOp::Push, 300, b"abcde"),
                (RenderOp::SetBlock, 300, b"xyz")
            ]
        );
    }

    #[test]
    fn invalid_framing_does_not_execute_a_prefix() {
        let mut batch = RenderBatch::default();
        batch.push(RenderOp::SetBlock, 1, &[], &[b"abc"]).unwrap();
        batch.push(RenderOp::Push, 1, &[], &[b"xyz"]).unwrap();
        let (message, payload) = batch.buffers();
        let reject = |req: &[u8], bytes: &[u8]| {
            let mut applied = false;
            assert!(
                visit::<AbiError>(req, bytes, |_| {
                    applied = true;
                    Ok(())
                })
                .is_err()
            );
            assert!(!applied);
        };
        for i in 0..message.len() {
            reject(&message[..i], payload);
        }
        reject(message, b"abcxy");
        reject(message, b"abcxyz!");
        reject(&[message, &[0]].concat(), payload);
        reject(&[1, 255, 0, 0, 0], &[]);
        reject(&[0], &[]);
        reject(&[65; 300], &[]);
        reject(&[1, 2, 0, 0, 1], &[0]);
    }
}

//! The ids that draws bind buffers at, and how many buffers, textures and
//! vertex attributes a program can have. A program names its buffers by
//! their [`ProgramBuffer`](crate::shaders::program::ProgramBuffer)s, whose
//! constructors give them their ids, and the engine's by theirs
//! ([`PAINT_PARAMS`](crate::shaders::program::PAINT_PARAMS),
//! [`PROJECTION`](crate::shaders::program::PROJECTION)): the ids here are
//! the layout that those constructors and the backends' bindings share.

use std::fmt;

/// The id a draw binds a buffer at: one of the engine's or a program's
/// blocks, below [`BUFFER_IDS`], or a vertex buffer that a program's vertex
/// stage reads as a storage buffer ([`VerticesBinding`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BufferBinding(pub(crate) u8);

impl BufferBinding {
    /// The id `id`, if a draw can bind a buffer there.
    #[must_use]
    pub const fn new(id: usize) -> Option<BufferBinding> {
        if id < FIRST_VERTICES_ID.index() + VERTICES_SLOTS { Some(BufferBinding(id as u8)) } else { None }
    }

    /// The id of a program's uniform block at uniform block slot `slot`.
    #[must_use]
    pub const fn uniform(slot: usize) -> Option<BufferBinding> {
        if slot < UNIFORM_SLOTS { Some(BufferBinding(FIRST_UNIFORM_ID.0 + slot as u8)) } else { None }
    }

    /// The id as a number, from 0.
    #[must_use]
    pub const fn index(self) -> usize {
        self.0 as usize
    }

    /// The ids of the engine's and a program's blocks.
    pub fn blocks() -> impl Iterator<Item = BufferBinding> {
        (0..BUFFER_IDS as u8).map(BufferBinding)
    }
}

impl fmt::Display for BufferBinding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// The id of a vertex buffer that a program's vertex stage reads as a
/// storage buffer, from [`FIRST_VERTICES_ID`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct VerticesBinding(pub(crate) BufferBinding);

impl VerticesBinding {
    /// The id of a program's vertex buffer at vertex buffer slot `slot`.
    #[must_use]
    pub const fn slot(slot: usize) -> Option<VerticesBinding> {
        if slot < VERTICES_SLOTS {
            Some(VerticesBinding(BufferBinding(FIRST_VERTICES_ID.0 + slot as u8)))
        } else {
            None
        }
    }

    /// The id a draw binds the buffer at.
    #[must_use]
    pub const fn binding(self) -> BufferBinding {
        self.0
    }
}

/// A program's texture slot: the index of a texture in its
/// [`textures`](crate::shaders::program::Program::textures), below
/// [`MAX_TEXTURES`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TextureSlot(pub(crate) u8);

impl TextureSlot {
    /// The slot as a number, from 0.
    #[must_use]
    pub const fn index(self) -> usize {
        self.0 as usize
    }

    /// Every slot.
    pub fn all() -> impl Iterator<Item = TextureSlot> {
        (0..MAX_TEXTURES as u8).map(TextureSlot)
    }
}

impl TryFrom<u32> for TextureSlot {
    type Error = TextureSlotOutOfRange;

    fn try_from(slot: u32) -> Result<TextureSlot, TextureSlotOutOfRange> {
        if (slot as usize) < MAX_TEXTURES { Ok(TextureSlot(slot as u8)) } else { Err(TextureSlotOutOfRange(slot)) }
    }
}

/// A texture slot past the [`MAX_TEXTURES`] a program can sample.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("texture slot {0} exceeds maximum ({MAX_TEXTURES})")]
pub struct TextureSlotOutOfRange(pub u32);

impl fmt::Display for TextureSlot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// The paint parameters' block
/// ([`GlobalPaintParamsUBO`](crate::shaders::layer_ubo::GlobalPaintParamsUBO)),
/// which the renderer binds for every draw.
pub const PAINT_PARAMS_ID: BufferBinding = BufferBinding(0);
/// The draw's index into the storage buffers it reads, `globalIndex`
/// ([`Draw::global_index`](crate::gpu::Draw::global_index)), which the
/// backend binds.
pub const GLOBAL_INDEX_ID: BufferBinding = BufferBinding(1);
/// A program's buffer of each draw's values that only its vertex stage
/// reads.
pub const VERTEX_DRAW_ID: BufferBinding = BufferBinding(2);
/// A program's buffer of each draw's values that only its fragment stage
/// reads.
pub const FRAGMENT_DRAW_ID: BufferBinding = BufferBinding(3);
/// A draw's projection block
/// ([`ProjectionUBO`](crate::shaders::layer_ubo::ProjectionUBO)).
pub const PROJECTION_ID: BufferBinding = BufferBinding(4);
/// The id of a program's uniform block at slot 0, and of its buffer of each
/// draw's values that both stages read; slot 1's is the next.
pub const FIRST_UNIFORM_ID: BufferBinding = BufferBinding(5);
/// How many uniform block slots a program has.
pub const UNIFORM_SLOTS: usize = 2;
/// The uniform and storage buffer ids, from 0: the engine's and a
/// program's blocks.
pub const BUFFER_IDS: usize = FIRST_UNIFORM_ID.index() + UNIFORM_SLOTS;
/// The id of a program's first vertex buffer that its vertex stage reads as
/// a storage buffer, after the blocks' ids.
pub const FIRST_VERTICES_ID: BufferBinding = BufferBinding(BUFFER_IDS as u8);
/// How many vertex buffers a program's vertex stage can read as storage
/// buffers, at the ids from [`FIRST_VERTICES_ID`].
pub const VERTICES_SLOTS: usize = 3;
/// How many textures a program can sample.
pub const MAX_TEXTURES: usize = 3;
/// How many vertex attributes a program can read.
pub const MAX_ATTRIBUTES: usize = 12;

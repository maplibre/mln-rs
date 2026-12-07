use std::ops::{BitOr, BitOrAssign};

use mln_wire::{Reader, Wire, Writer};

/// One render pass of a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Pass {
    /// The opaque pass, front to back.
    Opaque = 1 << 0,
    /// The translucent pass, back to front.
    Translucent = 1 << 1,
}

/// A set of render passes, such as those a layer or a draw draws in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Passes(u8);

const _: () = assert!(size_of::<Pass>() == 1 && size_of::<Passes>() == 1);

impl Passes {
    /// No pass.
    pub const EMPTY: Passes = Passes(0);
    /// Every pass.
    pub const ALL: Passes = Passes(Pass::Opaque as u8 | Pass::Translucent as u8);

    /// The set of `pass` alone.
    #[must_use]
    pub const fn only(pass: Pass) -> Passes {
        Passes(pass as u8)
    }

    /// Whether the set holds `pass`.
    #[inline]
    #[must_use]
    pub const fn contains(self, pass: Pass) -> bool {
        self.0 & pass as u8 != 0
    }

    /// Whether the set shares a pass with `other`.
    #[inline]
    #[must_use]
    pub const fn intersects(self, other: Passes) -> bool {
        self.0 & other.0 != 0
    }

    /// Whether the set holds no pass.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The passes of either set.
    #[must_use]
    pub const fn union(self, other: Passes) -> Passes {
        Passes(self.0 | other.0)
    }

    /// The set without `pass`.
    #[must_use]
    pub const fn without(self, pass: Pass) -> Passes {
        Passes(self.0 & !(pass as u8))
    }
}

impl BitOr for Passes {
    type Output = Passes;
    fn bitor(self, rhs: Passes) -> Passes {
        self.union(rhs)
    }
}

impl BitOrAssign for Passes {
    fn bitor_assign(&mut self, rhs: Passes) {
        self.0 |= rhs.0;
    }
}

impl Wire for Passes {
    fn write(&self, w: &mut Writer<'_>) {
        self.0.write(w);
    }

    fn read(r: &mut Reader<'_>) -> Option<Self> {
        let bits = u8::read(r)?;
        if bits & !Passes::ALL.0 != 0 {
            return r.fail("unknown render pass bits");
        }
        Some(Passes(bits))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_read_back_what_they_wrote_and_reject_unknown_bits() {
        for passes in [Passes::EMPTY, Passes::only(Pass::Opaque), Passes::only(Pass::Translucent), Passes::ALL] {
            let mut w = Writer::new();
            passes.write(&mut w);
            let bytes = w.finish().unwrap();
            assert_eq!(Passes::read(&mut Reader::new(&bytes)), Some(passes));
        }
        for bits in [1u8 << 2, 0xFF] {
            let mut w = Writer::new();
            bits.write(&mut w);
            let bytes = w.finish().unwrap();
            assert_eq!(Passes::read(&mut Reader::new(&bytes)), None, "{bits:#x}");
        }
    }
}

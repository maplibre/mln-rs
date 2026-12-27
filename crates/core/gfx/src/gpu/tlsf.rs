//! O(1) Two-Level Segregated Fit (TLSF) offset sub-allocator.
//!
//! Sub-allocates aligned byte ranges from a fixed-capacity backing region
//! (such as a GPU buffer page, a Vulkan `DeviceMemory` block, or a D3D12
//! `ID3D12Heap`) with O(1) allocation, O(1) deallocation, immediate
//! bidirectional coalescing, and zero internal fragmentation.

/// Number of second-level subdivisions per first-level power-of-two class
/// (`2^SLI_BITS = 8`, giving <= 12.5% search quantization slack).
const SLI_BITS: u32 = 3;
const SLI_COUNT: usize = 1 << SLI_BITS;
/// First-level classes: class 0 covers `0..8` bytes; class `k >= 1` covers
/// `[8 << (k - 1) .. 16 << (k - 1))`. 32 classes cover up to 16 GiB.
const FLI_COUNT: usize = 32;
const BIN_COUNT: usize = FLI_COUNT * SLI_COUNT;

/// Maximum capacity a single [`Tlsf`] pool tracks (`16 GiB - 1`).
pub const MAX_TLSF_CAPACITY: u64 = (16u64 << 30) - 1;

const NONE: u32 = u32::MAX;

/// A live sub-allocation returned by [`Tlsf::allocate`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TlsfAllocation {
    /// Byte offset from the start of the backing region.
    pub offset: u64,
    /// Requested byte length.
    pub size: u64,
    /// Internal node handle passed back to [`Tlsf::free`].
    node: u32,
}

#[derive(Clone, Copy, Debug)]
struct Node {
    offset: u64,
    size: u64,
    phys_prev: u32,
    phys_next: u32,
    bin_prev: u32,
    bin_next: u32,
    used: bool,
}

/// An O(1) TLSF offset sub-allocator over `[0..capacity)`.
pub struct Tlsf {
    capacity: u64,
    allocated_bytes: u64,
    allocated_count: u32,
    fl_bitmap: u32,
    sl_bitmap: [u8; FLI_COUNT],
    bin_heads: [u32; BIN_COUNT],
    nodes: Vec<Node>,
    free_nodes: Vec<u32>,
}

impl Tlsf {
    /// Creates an empty allocator covering `[0..capacity)`.
    ///
    /// Capacities above [`MAX_TLSF_CAPACITY`] are clamped to [`MAX_TLSF_CAPACITY`].
    #[must_use]
    pub fn new(capacity: u64) -> Self {
        let capacity = capacity.min(MAX_TLSF_CAPACITY);
        let mut tlsf = Self {
            capacity,
            allocated_bytes: 0,
            allocated_count: 0,
            fl_bitmap: 0,
            sl_bitmap: [0; FLI_COUNT],
            bin_heads: [NONE; BIN_COUNT],
            nodes: Vec::with_capacity(16),
            free_nodes: Vec::new(),
        };
        if capacity > 0 {
            let root = tlsf.alloc_node(Node {
                offset: 0,
                size: capacity,
                phys_prev: NONE,
                phys_next: NONE,
                bin_prev: NONE,
                bin_next: NONE,
                used: false,
            });
            tlsf.insert_free(root);
        }
        tlsf
    }

    /// Total capacity of the backing region in bytes.
    #[must_use]
    pub fn capacity(&self) -> u64 {
        self.capacity
    }

    /// Bytes currently allocated.
    #[must_use]
    pub fn allocated_bytes(&self) -> u64 {
        self.allocated_bytes
    }

    /// Bytes currently free (across all free blocks).
    #[must_use]
    pub fn free_bytes(&self) -> u64 {
        self.capacity.saturating_sub(self.allocated_bytes)
    }

    /// Whether no live sub-allocations remain.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.allocated_count == 0
    }

    /// Number of live sub-allocations.
    #[must_use]
    pub fn allocation_count(&self) -> u32 {
        self.allocated_count
    }

    /// Sub-allocates `size` bytes aligned to `alignment` (in bytes, `>= 1`).
    ///
    /// Returns `None` when no free block can satisfy the request or when
    /// `size == 0`.
    pub fn allocate(&mut self, size: u64, alignment: u64) -> Option<TlsfAllocation> {
        let alignment = alignment.max(1);
        if size == 0 || size > self.free_bytes() {
            return None;
        }

        // 1. Fast path: check the head of the exact insert bin (catches exact
        //    size reuse without 12.5% search rounding), then the rounded-up
        //    suitable bin for `size` (catches already-aligned free blocks).
        let node_idx = self
            .try_bin_head(mapping_insert(size), size, alignment)
            .or_else(|| {
                let (fl, sl) = mapping_search(size)?;
                let suitable = self.find_suitable_bin(fl, sl)?;
                self.try_bin_head(suitable, size, alignment)
            })
            .or_else(|| {
                // 2. Guaranteed O(1) alignment fallback: any block of length
                //    `size + (alignment - 1)` is guaranteed to contain an
                //    aligned range of `size` bytes.
                let padded = size.checked_add(alignment - 1)?;
                let (fl, sl) = mapping_search(padded)?;
                let suitable = self.find_suitable_bin(fl, sl)?;
                let head = self.bin_heads[bin_index(suitable.0, suitable.1)];
                (head != NONE).then_some(head)
            })?;

        let node = self.nodes[node_idx as usize];
        let aligned_start = node.offset.checked_next_multiple_of(alignment)?;
        let alloc_end = aligned_start.checked_add(size)?;
        let node_end = node.offset.checked_add(node.size)?;
        if alloc_end > node_end {
            return None;
        }

        self.remove_free(node_idx);
        self.nodes[node_idx as usize].used = true;

        // Return any leading alignment padding to the free list.
        if aligned_start > node.offset {
            let lead_size = aligned_start - node.offset;
            let phys_prev = self.nodes[node_idx as usize].phys_prev;
            let lead = self.alloc_node(Node {
                offset: node.offset,
                size: lead_size,
                phys_prev,
                phys_next: node_idx,
                bin_prev: NONE,
                bin_next: NONE,
                used: false,
            });
            if phys_prev != NONE {
                self.nodes[phys_prev as usize].phys_next = lead;
            }
            self.nodes[node_idx as usize].phys_prev = lead;
            self.nodes[node_idx as usize].offset = aligned_start;
            self.insert_free(lead);
        }

        self.nodes[node_idx as usize].size = size;

        // Return any trailing remainder to the free list.
        if node_end > alloc_end {
            let trail_size = node_end - alloc_end;
            let phys_next = self.nodes[node_idx as usize].phys_next;
            let trail = self.alloc_node(Node {
                offset: alloc_end,
                size: trail_size,
                phys_prev: node_idx,
                phys_next,
                bin_prev: NONE,
                bin_next: NONE,
                used: false,
            });
            if phys_next != NONE {
                self.nodes[phys_next as usize].phys_prev = trail;
            }
            self.nodes[node_idx as usize].phys_next = trail;
            self.insert_free(trail);
        }

        self.allocated_bytes = self.allocated_bytes.saturating_add(size);
        self.allocated_count = self.allocated_count.saturating_add(1);
        Some(TlsfAllocation { offset: aligned_start, size, node: node_idx })
    }

    /// Frees a sub-allocation previously returned by [`allocate`](Self::allocate)
    /// and coalesces immediately with free physical neighbors.
    pub fn free(&mut self, allocation: TlsfAllocation) {
        let idx = allocation.node;
        let Some(node) = self.nodes.get(idx as usize).copied() else {
            return;
        };
        if !node.used {
            return;
        }
        self.allocated_bytes = self.allocated_bytes.saturating_sub(node.size);
        self.allocated_count = self.allocated_count.saturating_sub(1);

        let mut offset = node.offset;
        let mut size = node.size;
        let mut phys_prev = node.phys_prev;
        let mut phys_next = node.phys_next;

        // Coalesce with preceding free neighbor.
        if phys_prev != NONE && !self.nodes[phys_prev as usize].used {
            let prev = self.nodes[phys_prev as usize];
            self.remove_free(phys_prev);
            offset = prev.offset;
            size = size.saturating_add(prev.size);
            let old_prev = phys_prev;
            phys_prev = prev.phys_prev;
            if phys_prev != NONE {
                self.nodes[phys_prev as usize].phys_next = idx;
            }
            self.recycle_node(old_prev);
        }

        // Coalesce with following free neighbor.
        if phys_next != NONE && !self.nodes[phys_next as usize].used {
            let next = self.nodes[phys_next as usize];
            self.remove_free(phys_next);
            size = size.saturating_add(next.size);
            let old_next = phys_next;
            phys_next = next.phys_next;
            if phys_next != NONE {
                self.nodes[phys_next as usize].phys_prev = idx;
            }
            self.recycle_node(old_next);
        }

        let merged = &mut self.nodes[idx as usize];
        merged.offset = offset;
        merged.size = size;
        merged.phys_prev = phys_prev;
        merged.phys_next = phys_next;
        merged.used = false;
        self.insert_free(idx);
    }

    fn try_bin_head(&self, (fl, sl): (usize, usize), size: u64, alignment: u64) -> Option<u32> {
        let head = self.bin_heads[bin_index(fl, sl)];
        if head == NONE {
            return None;
        }
        let node = self.nodes[head as usize];
        let aligned = node.offset.checked_next_multiple_of(alignment)?;
        let end = aligned.checked_add(size)?;
        let node_end = node.offset.checked_add(node.size)?;
        (end <= node_end).then_some(head)
    }

    fn find_suitable_bin(&self, fl: usize, sl: usize) -> Option<(usize, usize)> {
        let sl_map = self.sl_bitmap[fl] & (!0u8 << sl);
        if sl_map != 0 {
            return Some((fl, sl_map.trailing_zeros() as usize));
        }
        if fl + 1 >= FLI_COUNT {
            return None;
        }
        let fl_map = self.fl_bitmap & (!0u32 << (fl + 1));
        if fl_map == 0 {
            return None;
        }
        let next_fl = fl_map.trailing_zeros() as usize;
        let next_sl = self.sl_bitmap[next_fl].trailing_zeros() as usize;
        Some((next_fl, next_sl))
    }

    fn insert_free(&mut self, idx: u32) {
        let size = self.nodes[idx as usize].size;
        let (fl, sl) = mapping_insert(size);
        let bin = bin_index(fl, sl);
        let old_head = self.bin_heads[bin];
        self.nodes[idx as usize].bin_prev = NONE;
        self.nodes[idx as usize].bin_next = old_head;
        if old_head != NONE {
            self.nodes[old_head as usize].bin_prev = idx;
        }
        self.bin_heads[bin] = idx;
        self.sl_bitmap[fl] |= 1u8 << sl;
        self.fl_bitmap |= 1u32 << fl;
    }

    fn remove_free(&mut self, idx: u32) {
        let node = self.nodes[idx as usize];
        let (fl, sl) = mapping_insert(node.size);
        let bin = bin_index(fl, sl);

        if node.bin_prev == NONE {
            self.bin_heads[bin] = node.bin_next;
        } else {
            self.nodes[node.bin_prev as usize].bin_next = node.bin_next;
        }
        if node.bin_next != NONE {
            self.nodes[node.bin_next as usize].bin_prev = node.bin_prev;
        }
        self.nodes[idx as usize].bin_prev = NONE;
        self.nodes[idx as usize].bin_next = NONE;

        if self.bin_heads[bin] == NONE {
            self.sl_bitmap[fl] &= !(1u8 << sl);
            if self.sl_bitmap[fl] == 0 {
                self.fl_bitmap &= !(1u32 << fl);
            }
        }
    }

    fn alloc_node(&mut self, node: Node) -> u32 {
        if let Some(idx) = self.free_nodes.pop() {
            self.nodes[idx as usize] = node;
            idx
        } else {
            let idx = self.nodes.len() as u32;
            self.nodes.push(node);
            idx
        }
    }

    fn recycle_node(&mut self, idx: u32) {
        self.nodes[idx as usize].used = false;
        self.nodes[idx as usize].size = 0;
        self.free_nodes.push(idx);
    }
}

#[inline]
const fn bin_index(fl: usize, sl: usize) -> usize {
    fl * SLI_COUNT + sl
}

/// Maps `size` down to the bin whose lower bound is `<= size`.
#[inline]
const fn mapping_insert(size: u64) -> (usize, usize) {
    if size < SLI_COUNT as u64 {
        return (0, size as usize);
    }
    let msb = size.ilog2();
    let fl = (msb - (SLI_BITS - 1)) as usize;
    if fl >= FLI_COUNT {
        return (FLI_COUNT - 1, SLI_COUNT - 1);
    }
    let sl = ((size >> (msb - SLI_BITS)) & ((SLI_COUNT as u64) - 1)) as usize;
    (fl, sl)
}

/// Maps `size` up to the smallest bin whose lower bound is `>= size`.
#[inline]
const fn mapping_search(size: u64) -> Option<(usize, usize)> {
    if size < SLI_COUNT as u64 {
        return Some((0, size as usize));
    }
    let msb = size.ilog2();
    let shift = msb - SLI_BITS;
    let mask = (1u64 << shift) - 1;
    let Some(sum) = size.checked_add(mask) else {
        return None;
    };
    let rounded = sum & !mask;
    let msb2 = rounded.ilog2();
    let fl = (msb2 - (SLI_BITS - 1)) as usize;
    if fl >= FLI_COUNT {
        return None;
    }
    let sl = ((rounded >> (msb2 - SLI_BITS)) & ((SLI_COUNT as u64) - 1)) as usize;
    Some((fl, sl))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coalesces_adjacent_frees_and_reclaims_alignment_padding() {
        let mut tlsf = Tlsf::new(4096);
        let a = tlsf.allocate(100, 1).expect("a");
        assert_eq!(a.offset, 0);
        // Requires leading padding [100..256) which must be preserved and coalesced later.
        let b = tlsf.allocate(512, 256).expect("b");
        assert_eq!(b.offset, 256);
        let c = tlsf.allocate(100, 1).expect("c");
        assert_eq!(c.offset, 100, "leading alignment padding should be reusable immediately");
        assert_eq!(tlsf.allocated_bytes(), 712);

        tlsf.free(b);
        tlsf.free(a);
        tlsf.free(c);
        assert!(tlsf.is_empty());
        assert_eq!(tlsf.free_bytes(), 4096);

        // Full capacity must be contiguous again.
        let full = tlsf.allocate(4096, 4096).expect("full");
        assert_eq!(full.offset, 0);
        assert_eq!(full.size, 4096);
        tlsf.free(full);
        assert!(tlsf.is_empty());
    }

    #[test]
    fn handles_large_device_memory_alignments_and_random_churn() {
        let capacity = 64 * 1024 * 1024; // 64 MiB
        let mut tlsf = Tlsf::new(capacity);
        let mut live: Vec<TlsfAllocation> = Vec::new();
        let mut seed: u64 = 0x5eed_cafe_1234_5678;
        let mut next_u64 = || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            seed
        };

        let alignments = [4u64, 16, 256, 4096, 65536, 262_144];
        for _ in 0..4000 {
            let do_alloc = live.is_empty() || (next_u64() % 100) < 55;
            if do_alloc {
                let align = alignments[(next_u64() as usize) % alignments.len()];
                let size = 4 + (next_u64() % (512 * 1024));
                if let Some(alloc) = tlsf.allocate(size, align) {
                    assert_eq!(alloc.offset % align, 0, "misaligned offset");
                    assert_eq!(alloc.size, size);
                    assert!(alloc.offset + alloc.size <= capacity);
                    for other in &live {
                        let no_overlap =
                            alloc.offset + alloc.size <= other.offset || other.offset + other.size <= alloc.offset;
                        assert!(no_overlap, "overlapping allocations: {alloc:?} vs {other:?}");
                    }
                    live.push(alloc);
                }
            } else {
                let idx = (next_u64() as usize) % live.len();
                let alloc = live.swap_remove(idx);
                tlsf.free(alloc);
            }
        }

        for alloc in live {
            tlsf.free(alloc);
        }
        assert!(tlsf.is_empty());
        assert_eq!(tlsf.free_bytes(), capacity);
        let whole = tlsf.allocate(capacity, 65536).expect("fully coalesced");
        assert_eq!(whole.offset, 0);
        tlsf.free(whole);
    }

    #[test]
    fn exact_size_reuse_without_rounding_loss() {
        let mut tlsf = Tlsf::new(100_000);
        let a = tlsf.allocate(98_000, 16).expect("a");
        tlsf.free(a);
        // 98_000 is not a bin boundary; exact-bin check must still satisfy 99_500.
        let b = tlsf.allocate(99_500, 16).expect("b");
        assert_eq!(b.offset, 0);
        tlsf.free(b);
    }
}

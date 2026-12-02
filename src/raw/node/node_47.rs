//! [`Node47`] can contain at most 47 key-edge pairs.
//!
//! Note that, unlike [`crate::raw::node::Node3`] and [`crate::raw::node::Node15`],
//! [`crate::raw::node::Node47`]'s header **cannot** be updated in a single
//! atomic operation, and requires more careful reasoning.

use core::fmt::Debug;
use core::ops::Deref;
use core::ops::Shr;
use core::sync::atomic::Ordering;

use fearless_simd::Simd;
use fearless_simd::SimdBase as _;
use fearless_simd::SimdFrom as _;
use fearless_simd::SimdInt as _;
use fearless_simd::SimdMask as _;
use fearless_simd::u8x16;

use crate::raw::edge;
use crate::raw::node;
use crate::raw::node::Node;
use crate::raw::node::header;
use crate::raw::node::iter::KeyIndex;
use crate::raw::node::iter::KeyIter47;
use crate::stat;
use crate::sync::Atomic64;
use crate::sync::Atomic128;
use crate::sync::Convert;

const CAPACITY: usize = 47;

/// [`Node`] representation that contains at most 47 key-edge pairs.
#[repr(C, align(1024))]
#[derive(Default)]
pub(super) struct Node47(Node<CAPACITY, Header>);

const_assert_size_align!(Node47, 1024, 1024);

impl Node47 {
    pub(super) unsafe fn new_unchecked(keys: &[u8], edges: &[edge::Raw]) -> Box<Self> {
        validate!(crate::raw::is_unique(keys));
        validate!(keys.len() == edges.len());
        validate!(keys.len() <= CAPACITY);

        let mut node = Box::new(Self::default());

        for (i, key) in keys.iter().enumerate() {
            let (row, col) = Header::key_to_row_col(*key);
            let row = &mut node.0.header.indices[row as usize];
            let old = row.get();
            let new = old ^ (0x7F ^ i as u128) << col;
            row.set(new);
        }

        node.0
            .header
            .meta
            .set(Meta::new(keys.last().copied().unwrap(), keys.len()));

        for (out, r#in) in node.0.edges.iter_mut().zip(edges) {
            out.set(*r#in);
        }

        node
    }
}

impl Deref for Node47 {
    type Target = Node<CAPACITY, Header>;
    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

#[repr(C, align(16))]
#[derive(Clone)]
pub(super) struct Header {
    indices: [Atomic128<u128>; 16],
    // Place `meta` after `indices to make sure former
    // is 16-byte aligned for SIMD.
    meta: Atomic64<Meta>,
}

// NOTE: we fill in uninitialized indices with 0x7F as opposed to
// - 0x00:
//   - Readers can distinguish an uninitialized index without loading `meta`
//   - Writers don't have to serialize writes to `meta` and `indices`
// - 0xFF:
//   - AVX2 only supports signed byte-wise comparison
const UNINIT: u128 = 0x7F7F_7F7F_7F7F_7F7F_7F7F_7F7F_7F7F_7F7F;

impl Default for Header {
    fn default() -> Self {
        Self {
            indices: core::array::from_fn(|_| Atomic128::new(UNINIT)),
            meta: Atomic64::new(Meta::DEFAULT),
        }
    }
}

unsafe impl header::Header for Header {
    const TYPE: node::Type = node::Type::Node47;
    type KeyIter = KeyIter47;

    fn freeze(&self) -> usize {
        let mut old = self.meta.load(Ordering::Relaxed);
        while !old.is_frozen() {
            self.ensure_meta_consistent(old);
            match self.meta.compare_exchange(
                old,
                old.freeze(),
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(conflict) => old = conflict,
            }
        }
        old.len() as usize
    }

    fn get(&self, key: u8) -> Option<u8> {
        let (row, col) = Self::key_to_row_col(key);
        validate!(col < 128);
        let index = self.indices[row as usize].load(Ordering::Relaxed).shr(col) as u8;
        (index < CAPACITY as u8).then_some(index)
    }

    fn get_or_insert(&self, key: u8) -> Option<u8> {
        // NOTE: HERE BE DRAGONS
        //
        // A logical write requires two physical atomic CASes
        // at different memory locations: `meta` and `indices`.
        // We'll say we're in a  _consistent_ state if and only if
        // `indices[meta.last] == meta.len - 1`.
        // A logical read only requires one physical atomic load
        // at `indices`.
        //
        // A writer may only CAS `meta` while in a consistent state.
        // If the state is not consistent, the writer helps reach
        // a consistent state by CASing `indices`.
        // Readers can ignore consistency because we have writers
        // restore consistency after their write, before returning.
        loop {
            let old = self.meta.load(Ordering::Relaxed);

            // Must prevent load-load reordering
            // between `meta` and `indices`.
            crate::sync::atomic::fence(Ordering::Acquire);

            self.ensure_meta_consistent(old);

            let len = match self.get(key) {
                // We know either:
                // - `key == meta.last`, and we just ensured consistency.
                // - `key != meta.last`, and `key` was inserted before `meta.last`.
                Some(index) => return Some(index),
                // We know both:
                // - `key != meta.last`, or else we'd have ensured consistency.
                // - `key` has not yet been inserted.
                None => old.len(),
            };

            let new = if len == CAPACITY as u8 || old.is_frozen() {
                // `get(key)` cannot change because `meta` is now immutable.
                return None;
            } else {
                // `get(key)` can only change if another thread first
                // updates `meta`, in which case our CAS will fail.
                Meta::new(key, len as usize + 1)
            };

            match self
                .meta
                .compare_exchange(old, new, Ordering::Relaxed, Ordering::Relaxed)
            {
                Ok(_) => {
                    // Must prevent store-store reordering
                    // between `meta` and `indices`.
                    crate::sync::atomic::fence(Ordering::Release);

                    // Restore consistency so that readers can ignore
                    // `meta.last` and just load `indices`.
                    self.ensure_meta_consistent(new);
                    return Some(len);
                }
                Err(conflict) => {
                    // Length is strictly increasing
                    validate!(conflict.len() > len);
                    continue;
                }
            }
        }
    }

    // fn insert(&mut self, key: u8) -> Option<u8> {
    //     let old_meta = self.meta.get();
    //     let len = old_meta.len().value();
    //
    //     validate!(!old_meta.frozen());
    //     validate!(len <= 47);
    //
    //     if len == 47 {
    //         return None;
    //     }
    //
    //     let new_meta = old_meta.with_len(u6::new(len + 1)).with_last(key);
    //     self.meta.set(new_meta);
    //
    //     let (row, col) = Self::key_to_row_col(key);
    //
    //     let data = unsafe { self.data_unchecked_mut(row) };
    //
    //     let old_data = *data.get_mut();
    //     let hole = !(0xFFu64 << col);
    //     let new_data = old_data & hole | ((len as u64) << col);
    //
    //     *data.get_mut() = new_data;
    //     Some(len)
    // }

    fn keys<L: node::iter::Lower, U: node::iter::Upper>(
        &self,
        lower: L,
        upper: U,
        iter: &mut KeyIter47,
    ) {
        // NOTE: only writers need to ensure meta consistency
        let len = self.len();
        let indices = self.indices();
        fearless_simd::dispatch!(*crate::raw::SIMD, simd => {
            Header::keys_simd(simd, indices, len, lower, upper, iter);
        })
    }

    fn min<L: node::Lower>(&self, _lower: L) -> Option<KeyIndex> {
        todo!()
    }

    fn max<U: node::Upper>(&self, _upper: U) -> Option<KeyIndex> {
        todo!()
    }

    fn len(&self) -> usize {
        self.len() as usize
    }

    fn is_frozen(&self) -> bool {
        self.meta.load(Ordering::Relaxed).is_frozen()
    }
}

impl Header {
    fn ensure_meta_consistent(&self, meta: Meta) {
        let len = meta.len();
        validate!(len <= CAPACITY as u8);
        let index = len - 1;

        let key = meta.last();
        let (row, col) = Self::key_to_row_col(key);

        let row = &self.indices[row as usize];
        let old = row.load(Ordering::Relaxed);

        match (old >> col) as u8 {
            old if old == index => {
                stat::increment(stat::Counter::Node47Consistent);
                return;
            }
            old => validate_eq!(old, 0x7F, "old={:#x}, new={index:#x}", old),
        }

        let hole = !(0xFFu128 << col);
        let new = old & hole | ((index as u128) << col);

        match row.compare_exchange(old, new, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => {
                stat::increment(stat::Counter::Node47CasSuccess);
            }
            Err(conflict) => {
                stat::increment(stat::Counter::Node47CasFailure);

                // `conflict` must be superset of `new`, i.e.,
                // consistent but possibly more recent.
                validate!(
                    new.to_ne_bytes()
                        .into_iter()
                        .zip(conflict.to_ne_bytes())
                        .all(|(new, conflict)| new == conflict || new == 0x7F),
                    "new={new:#x?}, conflict={conflict:#x?}",
                );
            }
        }
    }

    fn key_to_row_col(key: u8) -> (u8, u8) {
        let row = key / 16;
        let col = (key % 16) * 8;
        (row, col)
    }

    pub(super) fn len(&self) -> u8 {
        self.meta.load(Ordering::Relaxed).len()
    }

    pub(super) fn indices(&self) -> [u128; 16] {
        core::array::from_fn(|i| self.indices[i].load(Ordering::Relaxed))
    }

    #[inline(always)]
    fn keys_simd<S: Simd, L: node::Lower, U: node::Upper>(
        simd: S,
        indices: [u128; 16],
        len: u8,
        lower: L,
        upper: U,
        out: &mut KeyIter47,
    ) {
        validate!(len <= 0x7F, "AVX2 only supports signed byte comparison");

        let len_i8x16 = simd.splat_i8x16(len as i8);
        let mut len = 0;

        if lower.get() > u8::MIN || upper.get() < u8::MAX {
            let i = lower.get() / 16;
            let j = upper.get() / 16;

            let mut keys = u8x16::from_fn(simd, |index| index as u8 + 16 * i);

            for chunk in indices[i as usize..=j as usize].iter().copied() {
                let chunk = simd.cvt_from_bytes_i8x16(u8x16::simd_from(simd, chunk.to_le_bytes()));

                let mask_len = chunk.simd_lt(len_i8x16);
                let mask_range = node::simd::mask_range(simd, keys, lower.get(), upper.get());
                let mask = mask_len & mask_range;

                let compressed =
                    node::simd::compress_u8x16(simd, mask, simd.cvt_to_bytes_i8x16(chunk), keys);

                let slice = unsafe {
                    core::mem::transmute::<&mut [KeyIndex], &mut [u16]>(
                        &mut out.0.entries[len as usize..][..16],
                    )
                };

                compressed.store_slice(slice);
                keys += simd.splat_u8x16(16);
                len += mask.to_bitmask().count_ones() as u8;
            }
        } else {
            let mut keys = u8x16::from_fn(simd, |index| index as u8);

            for chunk in indices.iter().copied() {
                let chunk = simd.cvt_from_bytes_i8x16(u8x16::simd_from(simd, chunk.to_le_bytes()));

                let mask_len = chunk.simd_lt(len_i8x16);
                let compressed = node::simd::compress_u8x16(
                    simd,
                    mask_len,
                    simd.cvt_to_bytes_i8x16(chunk),
                    keys,
                );

                let slice = unsafe {
                    core::mem::transmute::<&mut [KeyIndex], &mut [u16]>(
                        &mut out.0.entries[len as usize..][..16],
                    )
                };

                compressed.store_slice(slice);
                keys += simd.splat_u8x16(16);
                len += mask_len.to_bitmask().count_ones() as u8;
            }
        }

        out.0.head = 0;
        out.0.tail = len;
    }
}

impl Debug for Header {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Header")
            .field("indices", &format_args!("{:x?}", &self.indices))
            .field("meta", &self.meta)
            .finish()
    }
}

// Layout:
// - 0..8: last key byte appended
// - 8: frozen bit
// - 9..15: len
// - 15..64: zero
#[derive(Copy, Clone)]
struct Meta(u64);

impl Meta {
    const DEFAULT: Self = Self(0);

    const MASK_FROZEN: u64 = 1 << 8;
    const SHIFT_LEN: usize = 9;

    #[inline]
    const fn new(last: u8, len: usize) -> Self {
        validate!(len <= 47);
        Self(last as u64 | ((len as u64) << Self::SHIFT_LEN))
    }

    #[inline]
    const fn freeze(self) -> Self {
        validate!(!self.is_frozen());
        Self(self.0 | Self::MASK_FROZEN)
    }

    #[inline]
    const fn is_frozen(self) -> bool {
        self.0 & Self::MASK_FROZEN > 0
    }

    #[inline]
    const fn last(self) -> u8 {
        self.0 as u8
    }

    #[inline]
    const fn len(self) -> u8 {
        let len = self.0 >> Self::SHIFT_LEN;
        validate!(len <= 47);
        len as u8
    }
}

impl Convert<u64> for Meta {
    #[inline]
    fn into_raw(self) -> u64 {
        self.0
    }

    #[inline]
    unsafe fn from_raw_unchecked(raw: u64) -> Self {
        Self(raw)
    }
}

impl Debug for Meta {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Meta")
            .field("last", &self.last())
            .field("frozen", &self.is_frozen())
            .field("len", &self.len())
            .finish()
    }
}

#[cfg(feature = "proptest")]
impl proptest::arbitrary::Arbitrary for Header {
    type Parameters = (u8, u8);
    type Strategy = proptest::strategy::BoxedStrategy<Self>;

    fn arbitrary_with((min_len, max_len): Self::Parameters) -> Self::Strategy {
        use proptest::bits::SampledBitSetStrategy;
        use proptest::strategy::Strategy as _;

        assert!(min_len >= 1);
        assert!(max_len <= 47);

        (
            SampledBitSetStrategy::<crate::raw::set::Set256>::new(
                min_len as usize..=max_len as usize,
                u8::MIN as usize..=u8::MAX as usize,
            )
            .prop_map(|set| set.iter().collect::<Vec<_>>())
            .prop_shuffle(),
            bool::arbitrary(),
        )
            .prop_map(|(keys, frozen)| {
                let mut indices = [UNINIT; 16];
                for (i, key) in keys.iter().enumerate() {
                    let (row, col) = Self::key_to_row_col(*key);
                    indices[row as usize] ^= (0x7F ^ i as u128) << col;
                }

                let meta = Meta::new(keys.last().copied().unwrap(), keys.len());
                let meta = if frozen { meta.freeze() } else { meta };

                Self {
                    indices: core::array::from_fn(|i| crate::sync::Atomic128::new(indices[i])),
                    meta: crate::sync::Atomic64::new(meta),
                }
            })
            .boxed()
    }
}

#[cfg(test)]
mod tests {
    crate::raw::node::header::tests::impl_suite!(proptest::prelude::any_with::<
        crate::raw::node::node_47::Header,
    >((1, 47)));
}

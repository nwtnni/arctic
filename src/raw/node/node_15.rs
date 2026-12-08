//! [`Node15`] is linear and can contain at most 15 key-edge pairs.

use core::fmt::Debug;
use core::ops::Deref;
use core::ops::DerefMut;
use core::sync::atomic::Ordering;

use fearless_simd::Simd;
use fearless_simd::SimdBase as _;
use fearless_simd::SimdFrom as _;
use fearless_simd::SimdMask as _;
use fearless_simd::mask8x16;
use fearless_simd::u8x16;
use fearless_simd::u16x16;

use crate::raw::edge;
use crate::raw::node;
use crate::raw::node::KeyIter15;
use crate::raw::node::Node;
use crate::raw::node::header;
use crate::sync::Atomic128;
use crate::sync::Convert;

pub(super) const CAPACITY: usize = 15;

/// [`Node`] representation that contains at most 15 key-edge pairs.
#[derive(Debug, Default)]
#[repr(C, align(256))]
pub(super) struct Node15(Node<CAPACITY, Atomic128<Header>>);

const_assert_size_align!(Node15, 256, 256);

impl Node15 {
    pub(super) unsafe fn new_unchecked(keys: &[u8], edges: &[edge::Raw]) -> Box<Self> {
        validate!(crate::raw::is_unique(keys));
        validate!(keys.len() == edges.len());
        validate!(keys.len() <= CAPACITY);

        let mut node = Box::new(Self::default());

        let mut buffer = [0u8; 16];
        buffer[..keys.len()].copy_from_slice(keys);

        node.header = Atomic128::new(Header::new(u128::from_le_bytes(buffer), keys.len()));

        for (out, r#in) in node.0.edges.iter_mut().zip(edges) {
            out.set(*r#in);
        }

        node
    }
}

impl Deref for Node15 {
    type Target = Node<CAPACITY, Atomic128<Header>>;
    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for Node15 {
    #[inline]
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

// Layout:
// - 0..120: keys
// - 120: frozen
// - 121..125: len
#[derive(Copy, Clone, Default)]
pub(super) struct Header(u128);

impl Header {
    const MASK_FROZEN: u128 = (1 << 120);
    const SHIFT_LEN: usize = 121;

    #[inline]
    pub(super) const fn new(keys: u128, len: usize) -> Self {
        validate!(len <= 15);
        // Bytes above `len` are zero
        validate!(keys & !((1 << ((len as u32) << 3)) - 1) == 0);
        Self(keys | ((len as u128) << Self::SHIFT_LEN))
    }

    #[inline]
    pub(super) const fn freeze(self) -> Self {
        validate!(!self.is_frozen());
        Self(self.0 | Self::MASK_FROZEN)
    }

    #[inline]
    pub(super) const fn is_frozen(self) -> bool {
        self.0 & Self::MASK_FROZEN > 0
    }

    #[inline]
    pub(super) const fn len(self) -> u8 {
        let len = self.0 >> Self::SHIFT_LEN;
        validate!(len <= 15);
        len as u8
    }
}

unsafe impl header::Header for Atomic128<Header> {
    const TYPE: node::Type = node::Type::Node15;
    type KeyIter = KeyIter15;

    #[inline]
    fn freeze(&self) -> usize {
        let mut header = self.load(Ordering::Relaxed);

        while !header.is_frozen() {
            match self.compare_exchange(
                header,
                header.freeze(),
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(conflict) => header = conflict,
            }
        }

        header.len() as usize
    }

    #[inline]
    fn get(&self, key: u8) -> Option<u8> {
        let header = self.load(Ordering::Relaxed);
        let index = crate::simd::dispatch!(simd => header.get(simd, key));
        (index < header.len()).then_some(index)
    }

    #[inline]
    fn get_or_insert(&self, key: u8) -> Option<u8> {
        let mut old = self.load(Ordering::Relaxed);

        loop {
            let new = match old.get_or_insert(key) {
                Ok(index) => return Some(index),
                Err(None) => return None,
                Err(Some(new)) => new,
            };

            match self.compare_exchange(old, new, Ordering::Relaxed, Ordering::Relaxed) {
                Ok(_) => break Some(old.len()),
                Err(conflict) => old = conflict,
            }
        }
    }

    fn keys<L: node::Lower, U: node::Upper>(&self, lower: L, upper: U, iter: &mut KeyIter15) {
        let header = self.load(Ordering::Relaxed);
        let len = crate::simd::dispatch!(simd => {
            let (keys, len) = header.keys_simd(simd, lower, upper);
            keys.store_slice(unsafe {
                core::slice::from_raw_parts_mut(
                    iter as *mut KeyIter15 as *mut u16,
                    16
                )
            });
            len
        });
        iter.0.head = 0;
        iter.0.tail = len;
    }

    fn min<L: node::Lower>(&self, lower: L) -> Option<node::KeyIndex> {
        let header = self.load(Ordering::Relaxed);
        node::simd::min_15(header.into_raw(), header.len(), lower)
    }

    fn max<U: node::Upper>(&self, upper: U) -> Option<node::KeyIndex> {
        let header = self.load(Ordering::Relaxed);
        node::simd::max_15(header.into_raw(), header.len(), upper)
    }

    #[inline]
    fn len(&self) -> usize {
        self.load(Ordering::Relaxed).len() as usize
    }

    #[inline]
    fn is_frozen(&self) -> bool {
        self.load(Ordering::Relaxed).is_frozen()
    }
}

impl Header {
    #[inline]
    pub(super) fn get_or_insert(&self, key: u8) -> Result<u8, Option<Self>> {
        let index = crate::simd::dispatch!(simd => self.get(simd, key));
        let len = self.len();

        if index < len {
            return Ok(index);
        }

        if len >= CAPACITY as u8 || self.is_frozen() {
            return Err(None);
        }

        let key = (key as u128) << (len << 3);
        let value = (self.into_raw() | key) + (1u128 << Self::SHIFT_LEN);

        // SAFETY: `len < Self::LEN`
        Err(Some(unsafe { Self::from_raw_unchecked(value) }))
    }

    #[inline(always)]
    pub(super) fn get<S: Simd>(&self, simd: S, key: u8) -> u8 {
        let array = u8x16::simd_from(simd, self.into_raw().to_le_bytes());
        let key = u8x16::splat(simd, key);
        array.simd_eq(key).to_bitmask().trailing_zeros() as u8
    }

    #[inline(always)]
    pub(super) fn keys_simd<S: Simd, L: node::Lower, U: node::Upper>(
        &self,
        simd: S,
        lower: L,
        upper: U,
    ) -> (u16x16<S>, u8) {
        let len = self.len();
        let keys = u8x16::simd_from(simd, self.into_raw().to_le_bytes());
        let indices = u8x16::from_fn(simd, |index| index as u8);

        if lower.get() > u8::MIN || upper.get() < u8::MAX {
            let mask_len = mask8x16::from_bitmask(simd, (1u64 << len) - 1);
            let mask_range = node::simd::mask_range(simd, keys, lower.get(), upper.get());

            let mask = mask_len & mask_range;
            let len = mask.to_bitmask().count_ones() as u8;
            (node::simd::compress_u8x16(simd, mask, indices, keys), len)
        } else {
            (node::simd::interleave(simd, indices, keys), len)
        }
    }
}

impl Convert<u128> for Header {
    #[inline]
    fn into_raw(self) -> u128 {
        self.0
    }

    #[inline]
    unsafe fn from_raw_unchecked(raw: u128) -> Self {
        Self(raw)
    }
}

impl Debug for Header {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Header")
            .field(
                "keys",
                &format_args!(
                    "{:x?}",
                    &self.into_raw().to_le_bytes()[..self.len() as usize]
                ),
            )
            .field("frozen", &self.is_frozen())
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
                let mut buffer = [0u8; 16];
                buffer[..keys.len()].copy_from_slice(&keys);

                let header = Self::new(u128::from_le_bytes(buffer), keys.len());
                if frozen { header.freeze() } else { header }
            })
            .boxed()
    }
}

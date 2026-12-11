//! [`Node60`] can contain at most 60 key-edge pairs.

use core::ops::Deref;
use core::ops::DerefMut;
use core::sync::atomic::Ordering;

use fearless_simd::Simd;
use fearless_simd::SimdBase as _;
use fearless_simd::SimdFrom as _;
use fearless_simd::SimdMask as _;
use fearless_simd::u8x16;
use fearless_simd::u16x16;

use crate::raw::edge;
use crate::raw::node;
use crate::raw::node::KeyIter60;
use crate::raw::node::Node;
use crate::raw::node::header;
use crate::raw::node::node_15;
use crate::raw::set::Set256;
use crate::sync::Atomic128;
use crate::sync::Convert as _;

pub(super) const CAPACITY: usize = 60;

/// [`Node`] representation that contains at most 60 key-edge pairs.
#[derive(Debug, Default)]
#[repr(C, align(1024))]
pub(super) struct Node60(Node<CAPACITY, Header>);

const_assert_size_align!(Node60, 1024, 1024);

impl Node60 {
    pub(super) unsafe fn new_unchecked(keys: &[u8], edges: &[edge::Raw]) -> Box<Self> {
        validate!(crate::raw::is_unique(keys));
        validate!(keys.len() == edges.len());
        validate!(keys.len() <= CAPACITY);

        let mut node = Box::new(Self::default());
        node.header = Header::new(keys);

        for (out, r#in) in node.0.edges.iter_mut().zip(edges) {
            out.set(*r#in);
        }

        node
    }
}

impl Deref for Node60 {
    type Target = Node<CAPACITY, Header>;
    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for Node60 {
    #[inline]
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

#[derive(Clone, Debug, Default)]
#[repr(C, align(64))]
pub(super) struct Header([Atomic128<node_15::Header>; 4]);

impl Header {
    #[inline]
    fn new(keys: &[u8]) -> Self {
        let len = keys.len();
        Self(core::array::from_fn(|i| {
            let chunk = u128::from_le_bytes(core::array::from_fn(|j| {
                keys.get(15 * i + j).copied().unwrap_or(0)
            })) & ((1u128 << 120) - 1);

            Atomic128::new(node_15::Header::new(
                chunk,
                len.saturating_sub(i * 15).min(15),
            ))
        }))
    }
}

unsafe impl header::Header for Header {
    const TYPE: node::Type = node::Type::Node60;
    type KeyIter = KeyIter60;

    #[inline]
    fn freeze(&self) -> usize {
        self.0
            .iter()
            .map(|chunk| {
                let mut old = chunk.load(Ordering::Relaxed);

                while !old.is_frozen() {
                    match chunk.compare_exchange(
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
            })
            .sum()
    }

    #[inline]
    fn get(&self, key: u8) -> Option<u8> {
        crate::simd::dispatch!(simd => {
            Self::get_simd(simd, self.load(), key)
        })
    }

    #[inline(never)]
    fn get_or_insert(&self, key: u8) -> Option<u8> {
        let mut old = self.load();
        let mut frozen = false;

        #[expect(clippy::needless_range_loop)]
        'outer: for i in 0..4 {
            loop {
                let new = match old[i].get_or_insert(key) {
                    Ok(index) => return Some(i as u8 * 15 + index),
                    Err(Some(new)) if !frozen => new,
                    Err(None | Some(_)) => {
                        frozen |= old[i].is_frozen();
                        continue 'outer;
                    }
                };

                match self.0[i].compare_exchange(old[i], new, Ordering::Relaxed, Ordering::Relaxed)
                {
                    Ok(_) => return Some(i as u8 * 15 + old[i].len()),
                    Err(conflict) => old[i] = conflict,
                }
            }
        }

        None
    }

    fn keys<L: node::Lower, U: node::Upper>(&self, lower: L, upper: U, iter: &mut KeyIter60) {
        crate::simd::dispatch!(simd => {
            Self::keys_simd(simd, self.load(), lower, upper, iter);
        })
    }

    fn min<L: node::Lower>(&self, _lower: L) -> Option<node::KeyIndex> {
        todo!()
    }

    fn max<U: node::Upper>(&self, _upper: U) -> Option<node::KeyIndex> {
        todo!()
    }

    #[inline]
    fn len(&self) -> usize {
        self.load().into_iter().map(|chunk| chunk.len()).sum::<u8>() as usize
    }

    #[inline]
    fn is_frozen(&self) -> bool {
        self.0[0].load(Ordering::Relaxed).is_frozen()
    }
}

impl Header {
    #[inline(always)]
    fn get_simd<S: Simd>(simd: S, header: [node_15::Header; 4], key: u8) -> Option<u8> {
        let key = u8x16::splat(simd, key);

        let len_0 = header[0].len();
        let len_1 = header[1].len();
        let len_2 = header[2].len();
        let len_3 = header[3].len();

        let header_0 = u8x16::simd_from(simd, header[0].into_raw().to_le_bytes())
            .simd_eq(key)
            .to_bitmask()
            & ((1u64 << len_0) - 1);

        let header_1 = (u8x16::simd_from(simd, header[1].into_raw().to_le_bytes())
            .simd_eq(key)
            .to_bitmask()
            & ((1u64 << len_1) - 1))
            << 15;

        let header_2 = (u8x16::simd_from(simd, header[2].into_raw().to_le_bytes())
            .simd_eq(key)
            .to_bitmask()
            & ((1u64 << len_2) - 1))
            << 30;

        let header_3 = (u8x16::simd_from(simd, header[3].into_raw().to_le_bytes())
            .simd_eq(key)
            .to_bitmask()
            & ((1u64 << len_3) - 1))
            << 45;

        validate!(len_1 == 0 || len_0 == 15);
        validate!(len_2 == 0 || len_1 == 15);
        validate!(len_3 == 0 || len_2 == 15);

        let index = (header_0 | header_1 | header_2 | header_3).trailing_zeros() as u8;
        (index < len_0 + len_1 + len_2 + len_3).then_some(index)
    }

    #[inline(always)]
    fn keys_simd<S: Simd, L: node::Lower, U: node::Upper>(
        simd: S,
        header: [node_15::Header; 4],
        lower: L,
        upper: U,
        iter: &mut KeyIter60,
    ) {
        validate!(header[1].len() == 0 || header[0].len() == 15);
        validate!(header[2].len() == 0 || header[1].len() == 15);
        validate!(header[3].len() == 0 || header[2].len() == 15);

        let out = iter.as_u16_array_mut();
        let mut total = 0;

        #[expect(clippy::needless_range_loop)]
        for i in 0..4 {
            let (keys, partial) = header[i].keys_simd(simd, lower, upper);
            (keys + u16x16::splat(simd, i as u16 * 15))
                .store_slice(&mut out[total as usize..][..16]);
            total += partial;
        }

        iter.0.head = 0;
        iter.0.tail = total;

        validate_eq!(
            iter.0.entries[..iter.0.tail as usize]
                .iter()
                .map(|entry| entry.key)
                .collect::<Set256>()
                .len(),
            iter.0.tail as usize,
            "unique keys: {:?}",
            iter,
        );

        validate_eq!(
            iter.0.entries[..iter.0.tail as usize]
                .iter()
                .map(|entry| entry.index)
                .collect::<Set256>()
                .len(),
            iter.0.tail as usize,
            "unique index: {:?}\nlower={lower:?} upper={upper:?}\n{:x?}\n{:x?}\n{:x?}\n{:x?}",
            iter,
            header[0].keys_simd(simd, lower, upper),
            header[1].keys_simd(simd, lower, upper),
            header[2].keys_simd(simd, lower, upper),
            header[3].keys_simd(simd, lower, upper),
        );

        validate!(
            {
                let len = header.into_iter().map(|header| header.len()).sum::<u8>();
                iter.0.entries[..iter.0.tail as usize].iter().all(|entry| {
                    entry.key >= lower.get()
                        && entry.key <= upper.get()
                        && entry.index < len
                        && Self::get_simd(simd, header, entry.key) == Some(entry.index)
                })
            },
            "entries={:?}",
            &iter.0.entries,
        );
    }

    #[inline]
    fn load(&self) -> [node_15::Header; 4] {
        core::array::from_fn(|i| self.0[i].load(Ordering::Relaxed))
    }
}

#[cfg(feature = "proptest")]
impl proptest::arbitrary::Arbitrary for Header {
    type Parameters = (u8, u8);
    type Strategy = proptest::strategy::BoxedStrategy<Self>;

    fn arbitrary_with((min_len, max_len): Self::Parameters) -> Self::Strategy {
        use proptest::bits::SampledBitSetStrategy;
        use proptest::strategy::Strategy as _;

        SampledBitSetStrategy::<crate::raw::set::Set256>::new(
            min_len as usize..=max_len as usize,
            u8::MIN as usize..=u8::MAX as usize,
        )
        .prop_map(|set| set.iter().collect::<Vec<_>>())
        .prop_shuffle()
        .prop_map(|keys| Self::new(&keys))
        .boxed()
    }
}

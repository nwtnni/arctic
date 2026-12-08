//! SIMD acceleration for node operations.

#[cfg(target_arch = "x86_64")]
use core::arch::x86_64::{__m128i, __m256i, __mmask16};

use fearless_simd::Bytes as _;
use fearless_simd::Select;
use fearless_simd::Simd;
use fearless_simd::SimdBase as _;
use fearless_simd::SimdInto as _;
use fearless_simd::SimdMask;
use fearless_simd::mask8x16;
use fearless_simd::mask16x16;
use fearless_simd::u8x16;
use fearless_simd::u8x32;
use fearless_simd::u16x8;
use fearless_simd::u16x16;

use crate::raw::node;
use crate::raw::node::iter::KeyIndex;

#[inline]
pub(super) fn min_3<L: node::Lower>(keys: u64, len: u8, lower: L) -> Option<KeyIndex> {
    min_3_fallback(keys, len, lower)
}

#[inline]
fn min_3_fallback<L: node::Lower>(keys: u64, len: u8, lower: L) -> Option<KeyIndex> {
    iter_3(keys, len, lower, node::Unbound::<()>::default()).min()
}

#[inline]
pub(super) fn max_3<U: node::Upper>(keys: u64, len: u8, upper: U) -> Option<KeyIndex> {
    max_3_fallback(keys, len, upper)
}

#[inline]
fn max_3_fallback<U: node::Upper>(keys: u64, len: u8, upper: U) -> Option<KeyIndex> {
    iter_3(keys, len, node::Unbound::<()>::default(), upper).max()
}

#[inline]
pub(super) fn min_15<L: node::Lower>(keys: u128, len: u8, lower: L) -> Option<KeyIndex> {
    min_15_fallback(keys, len, lower)
}

#[inline]
fn min_15_fallback<L: node::Lower>(keys: u128, len: u8, lower: L) -> Option<KeyIndex> {
    iter_15(keys, len, lower, node::Unbound::<()>::default()).min()
}

#[inline]
pub(super) fn max_15<U: node::Upper>(keys: u128, len: u8, upper: U) -> Option<KeyIndex> {
    max_15_fallback(keys, len, upper)
}

#[inline]
fn max_15_fallback<U: node::Upper>(keys: u128, len: u8, upper: U) -> Option<KeyIndex> {
    iter_15(keys, len, node::Unbound::<()>::default(), upper).max()
}

/// https://en.wikipedia.org/wiki/Bitonic_sorter
/// https://github.com/Geolm/simd_bitonic
/// https://hal.inria.fr/hal-01512970v1/document
#[inline(always)]
#[cfg_attr(not(all(test, feature = "proptest")), expect(dead_code))]
pub(super) fn sort_u16x64<S: Simd>(simd: S, mut input: [u16x16<S>; 4], len: u8) -> [u16x16<S>; 4] {
    macro_rules! unroll {
        ($swizzle:expr, $select:expr) => {
            input[0] = bitonic_step::<$swizzle, $select, _>(simd, input[0]);
            input[1] = bitonic_step::<$swizzle, $select, _>(simd, input[1]);
            input[2] = bitonic_step::<$swizzle, $select, _>(simd, input[2]);
            input[3] = bitonic_step::<$swizzle, $select, _>(simd, input[3]);
        };
    }

    unroll!(RECOMBINE_2, SELECT_2);

    unroll!(RECOMBINE_4, SELECT_4);
    unroll!(SORT_2, SELECT_2);

    unroll!(RECOMBINE_8, SELECT_8);
    unroll!(SORT_4, SELECT_4);
    unroll!(SORT_2, SELECT_2);

    unroll!(RECOMBINE_16, SELECT_16);
    unroll!(SORT_8, SELECT_8);
    unroll!(SORT_4, SELECT_4);
    unroll!(SORT_2, SELECT_2);

    // Recombine 32
    let backward_1 = input[1].reverse();
    let backward_3 = input[3].reverse();

    input[1] = input[0].max(backward_1);
    input[3] = input[2].max(backward_3);

    input[0] = input[0].min(backward_1);
    input[2] = input[2].min(backward_3);

    unroll!(SORT_16, SELECT_16);
    unroll!(SORT_8, SELECT_8);
    unroll!(SORT_4, SELECT_4);
    unroll!(SORT_2, SELECT_2);

    if len <= 32 {
        return input;
    }

    // Recombine 64
    let forward_2 = input[2];
    let forward_3 = input[3];

    input[3] = input[0].reverse().max(forward_3);
    input[2] = input[1].reverse().max(forward_2);

    input[0] = input[0].min(forward_3.reverse());
    input[1] = input[1].min(forward_2.reverse());

    // Sort 32
    let forward_1 = input[1];
    let forward_3 = input[3];

    input[3] = input[2].max(forward_3);
    input[1] = input[0].max(forward_1);

    input[2] = input[2].min(forward_3);
    input[0] = input[0].min(forward_1);

    unroll!(SORT_16, SELECT_16);
    unroll!(SORT_8, SELECT_8);
    unroll!(SORT_4, SELECT_4);
    unroll!(SORT_2, SELECT_2);

    input
}

/// https://en.wikipedia.org/wiki/Bitonic_sorter
/// https://github.com/Geolm/simd_bitonic
/// https://hal.inria.fr/hal-01512970v1/document
#[inline(always)]
pub(super) fn sort_u16x16<S: Simd>(simd: S, mut input: u16x16<S>, len: u8) -> u16x16<S> {
    input = mask16x16::from_bitmask(simd, (1 << (len as u64)) - 1)
        .select(input, u16x16::splat(simd, 0xFF_FF));

    input = bitonic_step::<RECOMBINE_2, SELECT_2, _>(simd, input);

    input = bitonic_step::<RECOMBINE_4, SELECT_4, _>(simd, input);
    input = bitonic_step::<SORT_2, SELECT_2, _>(simd, input);

    input = bitonic_step::<RECOMBINE_8, SELECT_8, _>(simd, input);
    input = bitonic_step::<SORT_4, SELECT_4, _>(simd, input);
    input = bitonic_step::<SORT_2, SELECT_2, _>(simd, input);

    if len <= 8 {
        return input;
    }

    input = bitonic_step::<RECOMBINE_16, SELECT_16, _>(simd, input);
    input = bitonic_step::<SORT_8, SELECT_8, _>(simd, input);
    input = bitonic_step::<SORT_4, SELECT_4, _>(simd, input);
    bitonic_step::<SORT_2, SELECT_2, _>(simd, input)
}

/// -+-
///  |
/// -+-
const RECOMBINE_2: u64 = 0x6745_2301;
const SORT_2: u64 = RECOMBINE_2;
const SELECT_2: u64 = 0b1010_1010_1010_1010;

/// -+---
///  |
/// -|-+-
///  | |
/// -|-+-
///  |
/// -+---
const RECOMBINE_4: u64 = 0x4567_0123;
/// -+----
///  |
/// -|-+--
///  | |
/// -+-|--
///    |
/// ---+--
const SORT_4: u64 = 0x5476_1032;
const SELECT_4: u64 = 0b1100_1100_1100_1100;

/// -+-------
///  |
/// -|-+-----
///  | |
/// -|-|-+---
///  | | |
/// -|-|-|-+-
///  | | | |
/// -|-|-|-+-
///  | | |
/// -|-|-+---
///  | |
/// -|-+-----
///  |
/// -+-------
const RECOMBINE_8: u64 = 0x0123_4567;
/// -+-------
///  |
/// -|-+-----
///  | |
/// -|-|-+---
///  | | |
/// -|-|-|-+-
///  | | | |
/// -+-|-|-|-
///    | | |
/// ---+-|-|-
///      | |
/// -----+-|-
///        |
/// -------+-
const SORT_8: u64 = 0x3210_7654;
const SELECT_8: u64 = 0b1111_0000_1111_0000;

const RECOMBINE_16: u64 = 0x0123_4567;
const SORT_16: u64 = 0x7654_3210;
const SELECT_16: u64 = 0b1111_1111_0000_0000;

const fn decode(pattern: u64, index: u8) -> u8 {
    // `% 16` to repeat across lanes, `/ 2` for u16 granularity, `* 4` for bit width
    let shift = (index % 16 / 2) * 4;
    let select = (pattern >> shift) & 0b1111;
    // Mix bit from top/bottom u16 back in
    ((select << 1) | (index as u64 & 1)) as u8
}

#[inline(always)]
fn bitonic_step<const SWIZZLE: u64, const SELECT: u64, S: Simd>(
    simd: S,
    input: u16x16<S>,
) -> u16x16<S> {
    // Lane-crossing comparison requires different code path
    let swizzle = if const { SELECT == SELECT_16 } {
        swizzle::<SWIZZLE, true, _>(simd, input)
    } else {
        swizzle::<SWIZZLE, false, _>(simd, input)
    };
    let min = input.min(swizzle);
    let max = input.max(swizzle);
    mask16x16::from_bitmask(simd, SELECT).select(max, min)
}

fn swizzle<const SWIZZLE: u64, const SWAP: bool, S: Simd>(simd: S, input: u16x16<S>) -> u16x16<S> {
    // Lane-crossing comparison requires different code path
    let swap = if SWAP {
        // NOTE: didn't see a lane swap method
        let (lower, upper) = simd.split_u16x16(input);
        simd.combine_u16x8(upper, lower)
    } else {
        input
    };

    simd.swizzle_dyn_within_blocks_u16x16(
        swap,
        u8x32::from_fn(simd, |index| decode(SWIZZLE, index as u8)),
    )
}

/// Compress and interleave bytes from `lo` and `hi` specified by `mask` into
/// the lowest positions in the output register. The value of higher positions
/// is arbitrary.
#[inline(always)]
pub(super) fn compress_u8x16<S: Simd>(
    simd: S,
    mask: mask8x16<S>,
    lower: u8x16<S>,
    upper: u8x16<S>,
) -> u16x16<S> {
    #[cfg(target_arch = "x86_64")]
    if let Some(avx512) = simd.level().as_avx512() {
        return compress_u8x16_avx512(avx512, mask.into(), lower.into(), upper.into())
            .simd_into(simd);
    }

    #[cfg(target_arch = "x86_64")]
    if let Some(avx2) = simd.level().as_avx2() {
        return compress_u8x16_avx2(avx2, mask.into(), lower.into(), upper.into()).simd_into(simd);
    }

    // FIXME: aarch64 kernel using compact, expand
    // https://dougallj.github.io/asil/

    // FIXME: optimize?
    // https://stackoverflow.com/questions/77834169/what-is-a-fast-fallback-algorithm-which-emulates-pdep-and-pext-in-software
    let mask = mask.to_bitmask();
    let mut swizzle = simd.splat_u8x16(0);
    let mut j = 0;
    for i in 0..16 {
        if (mask & (1u64 << i)) > 0 {
            swizzle.as_mut_array()[j] = i;
            j += 1;
        }
    }

    let lower = simd.swizzle_dyn_within_blocks_u8x16(lower, swizzle);
    let upper = simd.swizzle_dyn_within_blocks_u8x16(upper, swizzle);
    interleave(simd, lower, upper)
}

fearless_simd::kernel! {
    fn compress_u8x16_avx512(
        avx512: Avx512,
        mask: __mmask16,
        lower: __m128i,
        upper: __m128i,
    ) -> __m256i {
        core::arch::x86_64::_mm256_mask_compress_epi16(
            avx512.splat_u8x32(0).into(),
            mask,
            interleave(
                avx512,
                lower.simd_into(avx512),
                upper.simd_into(avx512),
            ).into()
        )
    }
}

fearless_simd::kernel! {
    // https://stackoverflow.com/a/36951611
    // https://stackoverflow.com/a/61431303
    fn compress_u8x16_avx2(
        avx2: Avx2,
        mask: __mmask16,
        lower: __m128i,
        upper: __m128i,
    ) -> __m256i {
        use core::arch::x86_64::_pdep_u64;
        use core::arch::x86_64::_pext_u64;
        use core::arch::x86_64::_mm_cvtepu8_epi16;
        use core::arch::x86_64::_mm_cvtsi64_si128;

        let mask: mask8x16<_> = mask.simd_into(avx2);

        // Expand each bit to a nibble
        let mask = _pdep_u64(mask.to_bitmask(), 0x1111_1111_1111_1111)  * 0xF;

        // Select and compress masked nibbles
        let swizzle = _pext_u64(0xFEDC_BA98_7654_3210, mask);

        // Expand swizzle to low u8 of each u16 lane
        let swizzle: u8x16<_> = _mm_cvtepu8_epi16(_mm_cvtsi64_si128(swizzle as i64)).simd_into(avx2);

        // Shift high nibble of low u8 to low nibble of high u8
        let swizzle = (swizzle | (u16x8::from_bytes(swizzle) << 4).to_bytes())
            & avx2.splat_u8x16(0x0F);

        let lower = avx2.swizzle_dyn_within_blocks_u8x16(lower.simd_into(avx2), swizzle);
        let upper = avx2.swizzle_dyn_within_blocks_u8x16(upper.simd_into(avx2), swizzle);
        interleave(avx2, lower, upper).into()
    }
}

#[inline(always)]
pub(super) fn interleave<S: Simd>(simd: S, lower: u8x16<S>, upper: u8x16<S>) -> u16x16<S> {
    let (lower, upper) = simd.interleave_u8x16(lower, upper);
    let combined = simd.combine_u8x16(lower, upper);
    u16x16::from_bytes(combined)
}

#[inline(always)]
pub(super) fn mask_range<S: Simd>(simd: S, array: u8x16<S>, lower: u8, upper: u8) -> mask8x16<S> {
    array
        .max(simd.splat_u8x16(lower))
        .min(simd.splat_u8x16(upper))
        .simd_eq(array)
}

pub(super) fn iter_3<L: node::Lower, U: node::Upper>(
    keys: u64,
    len: u8,
    lower: L,
    upper: U,
) -> impl Iterator<Item = KeyIndex> {
    keys.to_le_bytes()
        .into_iter()
        .step_by(2)
        .take(len as usize)
        .enumerate()
        .filter(move |(_, key)| *key >= lower.get())
        .filter(move |(_, key)| *key <= upper.get())
        .map(|(index, key)| KeyIndex {
            index: index as u8,
            key,
        })
}

fn iter_15<L: node::Lower, U: node::Upper>(
    keys: u128,
    len: u8,
    lower: L,
    upper: U,
) -> impl Iterator<Item = KeyIndex> {
    keys.to_le_bytes()
        .into_iter()
        .take(len as usize)
        .enumerate()
        .filter(move |(_, key)| *key >= lower.get())
        .filter(move |(_, key)| *key <= upper.get())
        .map(|(index, key)| KeyIndex {
            index: index as u8,
            key,
        })
}

#[cfg(test)]
mod tests {
    use fearless_simd::SimdBase as _;
    use fearless_simd::SimdFrom as _;
    use fearless_simd::u16x16;

    use crate::raw::node::simd::sort_u16x16;
    use crate::raw::node::simd::sort_u16x64;

    #[cfg(feature = "proptest")]
    proptest::proptest! {
        #![proptest_config(proptest::test_runner::Config::with_cases(1_000_000))]

        #[test]
        fn sort_u16x16_correct(input in proptest::collection::vec(u16::MIN..=u16::MAX, 0..=16)) {
            use fearless_simd::SimdBase as _;

            let actual = fearless_simd::dispatch!(*crate::raw::SIMD, simd => {
                let len = input.len() as u8;
                let input = u16x16::from_fn(simd, |index| input.get(index).copied().unwrap_or(0));
                let output = sort_u16x16(simd, input, len);
                output.to_array()
            });

            let mut expected = input.clone();
            expected.sort_unstable();

            assert_eq!(&actual[..expected.len()], expected);
        }

        #[test]
        fn sort_u16x64_correct(input in proptest::collection::vec(u16::MIN..=u16::MAX, 0..=64)) {
            use fearless_simd::SimdBase as _;

            let actual  = fearless_simd::dispatch!(*crate::raw::SIMD, simd => {
                let len = input.len();
                let input = core::array::from_fn(|i| {
                    u16x16::from_fn(simd, |index| input.get(index + i * 16).copied().unwrap_or(0xFFFF))
                });
                let output = sort_u16x64(simd, input, len as u8);
                core::array::from_fn::<_, 4, _>(|i| {
                    output[i].to_array()
                }).concat()
            });

            let mut expected = input.clone();
            expected.sort_unstable();

            assert_eq!(&actual[..expected.len()], expected);
        }

        #[test]
        fn sort_u16x64_zero_one(input in proptest::bits::SampledBitSetStrategy::<u64>::new(0..=64, 0..64)) {
            use fearless_simd::SimdBase as _;

            let mut buffer = [0u16; 64];

            for (i, value) in buffer.iter_mut().enumerate() {
                *value = ((input >> i) & 1) as u16;
            }

            let actual  = fearless_simd::dispatch!(*crate::raw::SIMD, simd => {
                let input = core::array::from_fn(|i| {
                    u16x16::from_fn(simd, |index| buffer.get(index + i * 16).copied().unwrap())
                });
                let output = sort_u16x64(simd, input, 64);
                core::array::from_fn::<_, 4, _>(|i| {
                    output[i].to_array()
                }).concat()
            });

            buffer.sort_unstable();
            assert_eq!(actual, buffer);
        }
    }

    // https://en.wikipedia.org/wiki/Sorting_network#Zero-one_principle
    #[test]
    fn sort_u16x16_zero_one() {
        fearless_simd::dispatch!(*crate::raw::SIMD, simd =>{
            let mut buffer = [0u16; 16];

            for i in 0..=u16::MAX {
                for (j, value) in buffer.iter_mut().enumerate() {
                    *value = (i >> j) & 1;
                }

                let actual = sort_u16x16(simd, u16x16::simd_from(simd, buffer), 16).to_array();
                buffer.sort_unstable();
                assert_eq!(actual, buffer)
            }
        });
    }
}

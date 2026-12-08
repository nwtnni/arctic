//! SIMD acceleration for node operations.

#[cfg(target_arch = "x86_64")]
use core::arch::x86_64::{__m128i, __m256i, __mmask16};

use fearless_simd::Bytes as _;
use fearless_simd::Simd;
use fearless_simd::SimdBase as _;
use fearless_simd::SimdInto as _;
use fearless_simd::SimdMask;
use fearless_simd::mask8x16;
use fearless_simd::u8x16;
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

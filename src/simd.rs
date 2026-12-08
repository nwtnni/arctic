use fearless_simd::Select as _;
use fearless_simd::Simd;
use fearless_simd::SimdBase as _;
use fearless_simd::SimdMask as _;
use fearless_simd::mask16x16;
use fearless_simd::u8x32;
use fearless_simd::u16x16;

macro_rules! dispatch {
    ($($token:tt)*) => {
        fearless_simd::dispatch!(fearless_simd::Level::new(), $($token)*)
    }
}
pub(crate) use dispatch;

/// https://en.wikipedia.org/wiki/Bitonic_sorter
/// https://github.com/Geolm/simd_bitonic
/// https://hal.inria.fr/hal-01512970v1/document
#[inline(always)]
pub fn sort_u16x64<S: Simd>(simd: S, mut input: [u16x16<S>; 4], len: u8) -> [u16x16<S>; 4] {
    macro_rules! unroll {
        ($swizzle:expr, $select:expr) => {
            input[0] = bitonic_step::<$swizzle, $select, _>(simd, input[0]);
            input[1] = bitonic_step::<$swizzle, $select, _>(simd, input[1]);
            input[2] = bitonic_step::<$swizzle, $select, _>(simd, input[2]);
            input[3] = bitonic_step::<$swizzle, $select, _>(simd, input[3]);
        };
    }

    let mask = 1u64.unbounded_shl(len as u32).wrapping_sub(1);
    let fill = u16x16::splat(simd, 0xFF_FF);
    input[0] = mask16x16::from_bitmask(simd, mask).select(input[0], fill);
    input[1] = mask16x16::from_bitmask(simd, mask >> 16).select(input[1], fill);
    input[2] = mask16x16::from_bitmask(simd, mask >> 32).select(input[2], fill);
    input[3] = mask16x16::from_bitmask(simd, mask >> 48).select(input[3], fill);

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
pub fn sort_u16x16<S: Simd>(simd: S, mut input: u16x16<S>, len: u8) -> u16x16<S> {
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

#[cfg(test)]
mod tests {
    use fearless_simd::SimdBase as _;
    use fearless_simd::SimdFrom as _;
    use fearless_simd::u16x16;

    #[cfg(feature = "proptest")]
    proptest::proptest! {
        #![proptest_config(proptest::test_runner::Config::with_cases(1_000_000))]

        #[test]
        fn sort_u16x16_correct(input in proptest::collection::vec(u16::MIN..=u16::MAX, 0..=16)) {
            use fearless_simd::SimdBase as _;

            let actual = crate::simd::dispatch!(simd => {
                let len = input.len() as u8;
                let input = u16x16::from_fn(simd, |index| input.get(index).copied().unwrap_or(0));
                let output = super::sort_u16x16(simd, input, len);
                output.to_array()
            });

            let mut expected = input.clone();
            expected.sort_unstable();

            assert_eq!(&actual[..expected.len()], expected);
        }

        #[test]
        fn sort_u16x64_correct(input in proptest::collection::vec(u16::MIN..=u16::MAX, 0..=64)) {
            use fearless_simd::SimdBase as _;

            let actual  = crate::simd::dispatch!(simd => {
                let len = input.len();
                let input = core::array::from_fn(|i| {
                    u16x16::from_fn(simd, |index| input.get(index + i * 16).copied().unwrap_or(0))
                });
                let output = super::sort_u16x64(simd, input, len as u8);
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

            let actual  = crate::simd::dispatch!(simd => {
                let input = core::array::from_fn(|i| {
                    u16x16::from_fn(simd, |index| buffer.get(index + i * 16).copied().unwrap())
                });
                let output = super::sort_u16x64(simd, input, 64);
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
        crate::simd::dispatch!(simd =>{
            let mut buffer = [0u16; 16];

            for i in 0..=u16::MAX {
                for (j, value) in buffer.iter_mut().enumerate() {
                    *value = (i >> j) & 1;
                }

                let actual = super::sort_u16x16(simd, u16x16::simd_from(simd, buffer), 16).to_array();
                buffer.sort_unstable();
                assert_eq!(actual, buffer)
            }
        });
    }
}

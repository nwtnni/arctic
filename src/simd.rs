use fearless_simd::Select as _;
use fearless_simd::Simd;
use fearless_simd::SimdBase as _;
use fearless_simd::SimdCombine as _;
use fearless_simd::SimdFrom as _;
use fearless_simd::SimdMask as _;
use fearless_simd::SimdSplit as _;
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
        ($xor:expr) => {
            bitonic_step::<$xor, _>(simd, &mut input[0]);
            bitonic_step::<$xor, _>(simd, &mut input[1]);
            bitonic_step::<$xor, _>(simd, &mut input[2]);
            bitonic_step::<$xor, _>(simd, &mut input[3]);
        };
    }

    let mask = 1u64.unbounded_shl(len as u32).wrapping_sub(1);
    let fill = u16x16::splat(simd, 0xFF_FF);
    input[0] = mask16x16::from_bitmask(simd, mask).select(input[0], fill);
    input[1] = mask16x16::from_bitmask(simd, mask >> 16).select(input[1], fill);
    input[2] = mask16x16::from_bitmask(simd, mask >> 32).select(input[2], fill);
    input[3] = mask16x16::from_bitmask(simd, mask >> 48).select(input[3], fill);

    unroll!(0b0001);

    unroll!(0b0011);
    unroll!(0b0001);

    unroll!(0b0111);
    unroll!(0b0010);
    unroll!(0b0001);

    unroll!(0b1111);
    unroll!(0b0100);
    unroll!(0b0010);
    unroll!(0b0001);

    // Merge 32
    let backward_1 = input[1].reverse();
    let backward_3 = input[3].reverse();

    input[1] = input[0].max(backward_1);
    input[3] = input[2].max(backward_3);

    input[0] = input[0].min(backward_1);
    input[2] = input[2].min(backward_3);

    unroll!(0b1000);
    unroll!(0b0100);
    unroll!(0b0010);
    unroll!(0b0001);

    if len <= 32 {
        return input;
    }

    // Merge 64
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

    unroll!(0b1000);
    unroll!(0b0100);
    unroll!(0b0010);
    unroll!(0b0001);

    input
}

/// https://en.wikipedia.org/wiki/Bitonic_sorter
/// https://github.com/Geolm/simd_bitonic
/// https://hal.inria.fr/hal-01512970v1/document
#[inline(always)]
pub fn sort_u16x16<S: Simd>(simd: S, mut input: u16x16<S>, len: u8) -> u16x16<S> {
    input = mask16x16::from_bitmask(simd, (1 << (len as u64)) - 1)
        .select(input, u16x16::splat(simd, 0xFF_FF));

    // -+-
    //  |
    // -+-
    bitonic_step::<0b0001, _>(simd, &mut input);

    // -+---
    //  |
    // -|-+-
    //  | |
    // -|-+-
    //  |
    // -+---
    bitonic_step::<0b0011, _>(simd, &mut input);
    bitonic_step::<0b0001, _>(simd, &mut input);

    // -+-------
    //  |
    // -|-+-----
    //  | |
    // -|-|-+---
    //  | | |
    // -|-|-|-+-
    //  | | | |
    // -|-|-|-+-
    //  | | |
    // -|-|-+---
    //  | |
    // -|-+-----
    //  |
    // -+-------
    bitonic_step::<0b0111, _>(simd, &mut input);
    // -+----
    //  |
    // -|-+--
    //  | |
    // -+-|--
    //    |
    // ---+--
    bitonic_step::<0b0010, _>(simd, &mut input);
    bitonic_step::<0b0001, _>(simd, &mut input);

    if len <= 8 {
        return input;
    }

    bitonic_step::<0b1111, _>(simd, &mut input);
    // -+-------
    //  |
    // -|-+-----
    //  | |
    // -|-|-+---
    //  | | |
    // -|-|-|-+-
    //  | | | |
    // -+-|-|-|-
    //    | | |
    // ---+-|-|-
    //      | |
    // -----+-|-
    //        |
    // -------+-
    bitonic_step::<0b0100, _>(simd, &mut input);
    bitonic_step::<0b0010, _>(simd, &mut input);
    bitonic_step::<0b0001, _>(simd, &mut input);

    input
}

#[inline(always)]
fn bitonic_step<const XOR: u8, S: Simd>(simd: S, input: &mut u16x16<S>) {
    // HACK: work around `within_blocks`
    let swizzle = if const { XOR >= 0b1000 } {
        let (lower, upper) = input.split();
        upper.combine(lower)
    } else {
        *input
    }
    .swizzle_dyn_within_blocks(
        u8x32::simd_from(simd, INDICES)
            // Adjust for u16 XOR vs. u8 swizzle
            ^ u8x32::splat(simd, XOR << 1)
            // HACK: work around `within_blocks`
            & u8x32::splat(simd, 0b1111),
    );

    let min = input.min(swizzle);
    let max = input.max(swizzle);

    let select = const {
        match XOR.ilog2() {
            0 => 0b1010_1010_1010_1010,
            1 => 0b1100_1100_1100_1100,
            2 => 0b1111_0000_1111_0000,
            3 => 0b1111_1111_0000_0000,
            _ => unimplemented!(),
        }
    };

    *input = mask16x16::from_bitmask(simd, select).select(max, min);
}

const INDICES: [u8; 32] = {
    let mut indices = [0; 32];
    let mut i = 0;
    while i < 32 {
        indices[i as usize] = i % 16;
        i += 1;
    }
    indices
};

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

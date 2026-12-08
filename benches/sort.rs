use criterion::BatchSize;
use criterion::BenchmarkId;
use criterion::Criterion;
use criterion::criterion_group;
use criterion::criterion_main;
use fearless_simd::SimdBase as _;
use fearless_simd::u16x16;
use rand::Rng;
use rand::RngExt as _;
use rand::SeedableRng as _;

#[derive(Copy, Clone, Debug)]
enum Sort {
    Simd,
    Std,
}

fn sort_16(criterion: &mut Criterion) {
    let mut group = criterion.benchmark_group("sort 16");
    let mut rng = rand::rngs::SmallRng::from_seed(core::array::from_fn(|i| i as u8));

    for sort in [Sort::Std, Sort::Simd] {
        for len in [8, 16] {
            group.bench_with_input(
                BenchmarkId::from_parameter(format!("sort={sort:?} len={len}")),
                &(sort, len),
                |bencher, (sort, len)| {
                    bencher.iter_batched_ref(
                        || unsorted(&mut rng, *len),
                        |unsorted| match sort {
                            Sort::Std => unsorted.sort_unstable(),
                            Sort::Simd => {
                                fearless_simd::dispatch!(
                                    fearless_simd::Level::new(),
                                    simd => {
                                        core::hint::black_box(arctic::simd::sort_u16x16(
                                            simd,
                                            u16x16::from_fn(simd, |i| unsorted.get(i).copied().unwrap_or(0xFFFF)),
                                            *len as u8
                                        ));
                                    }
                                );
                            }
                        },
                        BatchSize::SmallInput,
                    )
                },
            );
        }
    }
}

fn sort_64(criterion: &mut Criterion) {
    let mut group = criterion.benchmark_group("sort 64");
    let mut rng = rand::rngs::SmallRng::from_seed(core::array::from_fn(|i| i as u8));

    for sort in [Sort::Std, Sort::Simd] {
        for len in [16, 32, 64] {
            group.bench_with_input(
                BenchmarkId::from_parameter(format!("sort={sort:?} len={len}")),
                &(sort, len),
                |bencher, (sort, len)| {
                    bencher.iter_batched_ref(
                        || unsorted(&mut rng, *len),
                        |unsorted| match sort {
                            Sort::Std => unsorted.sort_unstable(),
                            Sort::Simd => {
                                fearless_simd::dispatch!(
                                    fearless_simd::Level::new(),
                                    simd => {
                                        core::hint::black_box(arctic::simd::sort_u16x64(
                                            simd,
                                            core::array::from_fn::<_, 4, _>(|i| {
                                                u16x16::from_fn(simd, |j| {
                                                    unsorted.get(i * 16 + j).copied().unwrap_or(0xFFFF)
                                                })
                                            }),
                                            *len as u8
                                        ));
                                    }
                                );
                            }
                        },
                        BatchSize::SmallInput,
                    )
                },
            );
        }
    }
}

fn unsorted<R: Rng>(mut rng: R, len: usize) -> Vec<u16> {
    (0..len).map(|_| rng.random()).collect()
}

criterion_group!(name = sort; config = Criterion::default(); targets = sort_16, sort_64);
criterion_main!(sort);

#![cfg(feature = "proptest")]

use core::convert::Infallible;
use core::ops::ControlFlow;

use arctic::Key;
use arctic::SequentialMap;
use arctic::sequential::Value;
use arctic::test::DebugAllocator;
use arctic::test::Op;

#[global_allocator]
static ALLOCATOR: DebugAllocator = DebugAllocator;

fn sequential_random<K, V>(trace: Vec<Op<K, V>>)
where
    K: Key,
    K::Borrowed: Ord,
    V: Value + Clone,
{
    let before = DebugAllocator::snapshot();
    let mut map = SequentialMap::<K, V>::new();

    for op in trace.iter() {
        match op {
            Op::Get(key) => {
                let _ = map.get(key.borrow());
            }
            Op::Update(key, value) => {
                let _ = map.update(key.borrow(), value.clone());
            }
            Op::Insert(key, value) => {
                let _ = map.insert(key.as_insert(), value.clone());
            }
            Op::Upsert(key, value) => {
                let _ = map.upsert(key.as_insert(), value.clone());
            }
            Op::Remove(key) => {
                let _ = map.remove(key.borrow());
            }
            Op::Range {
                descend,
                lower,
                upper,
            } => {
                let _ = map
                    .range(lower.borrow()..=upper.borrow())
                    .entries(if *descend {
                        arctic::Order::Descend
                    } else {
                        arctic::Order::Ascend
                    })
                    .try_fold((), |(), (_key, _value)| {
                        ControlFlow::<Infallible>::Continue(())
                    });
            }
        }
    }

    drop(map);
    let after = DebugAllocator::snapshot();
    assert_eq!(before, after);
}

fn sequential_upsert<K, V>(entries: Vec<(K, V)>)
where
    K: Key,
    K::Borrowed: Ord + core::fmt::Debug,
    V: Value + Clone,
{
    let before = DebugAllocator::snapshot();
    let mut map = SequentialMap::<K, V>::new();

    for (key, value) in &entries {
        let _ = map.upsert(key.as_insert(), value.clone());
    }

    drop(map);
    let after = DebugAllocator::snapshot();
    assert_eq!(before, after);
}

macro_rules! impl_suite {
    ($module:ident, $key:ty, $value:ty) => {
        mod $module {
            use proptest::arbitrary::any;
            use proptest::collection::vec;
            use proptest::test_runner::Config;

            proptest::proptest! {
                #![proptest_config(Config {
                    // fork: true,
                    ..Config::with_cases(100_000)
                })]

                #[test]
                fn sequential_random(trace in vec(
                    any::<arctic::test::Op<$key, $value>>(),
                    1..64,
                )) {
                    super::sequential_random(trace);
                }

                #[test]
                fn sequential_upsert(trace in vec(
                    any::<($key, $value)>(),
                    1..64,
                )) {
                    super::sequential_upsert(trace);
                }
            }
        }
    };
}

impl_suite!(u64_u64, u64, u64);
impl_suite!(u64_box_u64, u64, Box<u64>);
impl_suite!(u64_rc_u64, u64, std::rc::Rc<u64>);
impl_suite!(u64_arc_u64, u64, arctic::concurrent::value::Arc<u64>);

impl_suite!(
    boxed_slice_non_null_u64,
    arctic::key::BoxedSlice<arctic::key::NonNull>,
    u64
);
impl_suite!(
    boxed_str_terminated_z_u64,
    arctic::key::BoxedStr<arctic::key::Terminated<b'z'>>,
    u64
);

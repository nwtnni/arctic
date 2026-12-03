#![cfg(all(feature = "proptest", not(feature = "shuttle")))]

use arctic::Key;
use arctic::SequentialMap;
use arctic::sequential::Value;
use arctic::test::DebugAllocator;
use arctic::test::Op;

#[global_allocator]
static ALLOCATOR: DebugAllocator = DebugAllocator;

fn no_leak_sequential<K, V>(trace: Vec<Op<K, V>>)
where
    K: Key,
    V: Value + Clone,
{
    let before = DebugAllocator::snapshot();
    let mut map = SequentialMap::<K, V>::new();

    for op in trace.iter() {
        match op {
            Op::Get(_) | Op::Range { .. } => (),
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
        }
    }

    drop(map);
    let after = DebugAllocator::snapshot();
    assert_eq!(before, after);
}

macro_rules! impl_suite {
    ($module:ident, $key:ty, $value:ty) => {
        mod $module {
            use arctic::test::Op;
            use proptest::arbitrary::any;
            use proptest::collection::vec;
            use proptest::strategy::Strategy as _;
            use proptest::test_runner::Config;

            proptest::proptest! {
                #![proptest_config(Config {
                    // fork: true,
                    ..Config::with_cases(1_000)
                })]

                #[test]
                fn no_leak_sequential(trace in vec(
                    any::<arctic::test::Op<$key, $value>>()
                        .prop_filter(
                            "Skip read-only ops",
                            |op| !matches!(op, Op::Get(_) | Op::Range { .. })
                        ),
                    1..64,
                )) {
                    super::no_leak_sequential(trace);
                }
            }
        }
    };
}

impl_suite!(u64_u64, u64, u64);
impl_suite!(u64_box_u64, u64, Box<u64>);
impl_suite!(u64_rc_u64, u64, std::rc::Rc<u64>);
impl_suite!(u64_arc_u64, u64, arctic::concurrent::value::Arc<u64>);

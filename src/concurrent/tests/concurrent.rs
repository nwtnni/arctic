use core::hash::Hash;
use std::collections::HashMap;

use crate::ConcurrentMap;
use crate::Key;
use crate::Order;

// When each key is upserted and removed by all threads,
// each upsert is observed exactly once and the final map is empty.
fn upsert_remove<K>(thread_count: usize, keys: Vec<K>)
where
    K: Key + Send + Sync + 'static + Hash + Eq,
{
    crate::sync::check_pct(1_000, 8, move || {
        let map = &ConcurrentMap::<K, u64>::new();
        let keys = &keys;

        crate::sync::thread::scope(move |scope| {
            let mut global = (0..thread_count)
                .map(|thread_id| {
                    scope.spawn(move || {
                        let mut local = HashMap::new();
                        let mut observe = |thread_id: u64, key| {
                            local.entry(key).or_insert_with(|| vec![0u8; thread_count])
                                [thread_id as usize] += 1
                        };

                        for key in keys {
                            if let Some(thread_id) =
                                map.upsert(key.as_insert(), thread_id as u64).old()
                            {
                                observe(*thread_id, key);
                            }

                            if let Some(thread_id) = map.remove(key.borrow()) {
                                observe(*thread_id, key);
                            }
                        }

                        local
                    })
                })
                .collect::<Vec<_>>()
                .into_iter()
                .map(|handle| handle.join())
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
                .into_iter()
                // Combine local observations into global
                .fold(HashMap::new(), |mut global, local| {
                    local.into_iter().for_each(|(key, threads)| {
                        global
                            .entry(key)
                            .or_insert_with(|| vec![0; thread_count])
                            .iter_mut()
                            .zip(threads)
                            .for_each(|(global, local)| *global += local)
                    });
                    global
                });

            for key in keys {
                global
                    .get_mut(key)
                    .unwrap()
                    .iter_mut()
                    .for_each(|count| *count = count.checked_sub(1).unwrap())
            }

            assert_eq!(global.values().flatten().sum::<u8>(), 0);
            assert_eq!(map.all().values(Order::Ascend).count(), 0);
        });
    });
}

macro_rules! impl_suite {
    ($module:ident, $key:ty) => {
        mod $module {
            use proptest::arbitrary::any;
            use proptest::collection::vec;

            proptest::proptest! {
                #![proptest_config(proptest::test_runner::Config::with_cases(1_000))]

                #[test]
                fn upsert_remove(thread_count in 2usize..8, key in vec(any::<$key>(), 1..4)) {
                    super::upsert_remove(thread_count, key);
                }
            }
        }
    };
}

impl_suite!(u16, u16);
impl_suite!(u64, u64);
impl_suite!(u128, u128);
impl_suite!(
    boxed_str_non_null,
    crate::key::BoxedStr<crate::key::NonNull>
);

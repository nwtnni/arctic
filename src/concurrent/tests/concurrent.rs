use core::cell::Cell;
use core::hash::Hash;
use std::collections::HashMap;

use crate::ConcurrentMap;
use crate::Key;
use crate::Order;

// When each key is upserted and removed by all threads,
// each upsert is observed exactly once and the final map is empty.
fn upsert_remove<B, K, C>(thread_count: usize, keys: Vec<B>, convert: C)
where
    B: Send + Sync + 'static,
    K: Key + Send + Sync + Hash + Eq,
    K::Borrowed: Send + Sync + Hash + Eq,
    C: Fn(&B) -> K + Send + Sync + 'static,
{
    crate::sync::check_pct(1_000, 8, move || {
        let keys = &keys.iter().map(&convert).collect::<Vec<_>>();
        let map = &ConcurrentMap::<K, u64>::new();

        let mut global = Observer::join(thread_count, move |thread_id, local| {
            for key in keys {
                if let Some(thread_id) = map.upsert(key.as_insert(), thread_id).old() {
                    local.observe(*thread_id, key.borrow());
                }

                if let Some(thread_id) = map.remove(key.borrow()) {
                    local.observe(*thread_id, key.borrow());
                }
            }
        });

        for key in keys {
            global
                .observations
                .get_mut(key.borrow())
                .unwrap()
                .iter_mut()
                .for_each(|count| *count = count.checked_sub(1).unwrap())
        }

        assert_eq!(global.observations.values().flatten().sum::<u8>(), 0);
        assert_eq!(map.all().values(Order::Ascend).count(), 0);
    });
}

// Exactly one insert suceeds per key.
fn insert<B, K, C>(thread_count: usize, keys: Vec<B>, convert: C)
where
    B: Send + Sync + 'static,
    K: Key + Send + Sync + Hash + Eq,
    K::Borrowed: Send + Sync + Hash + Eq,
    C: Fn(&B) -> K + Send + Sync + 'static,
{
    crate::sync::check_pct(1_000, 8, move || {
        let keys = &keys.iter().map(&convert).collect::<Vec<_>>();
        let map = &ConcurrentMap::<K, u64>::new();

        let global = Observer::join(thread_count, move |thread_id, local| {
            for key in keys {
                if let Ok(thread_id) = map.insert(key.as_insert(), thread_id) {
                    local.observe(*thread_id, key.borrow());
                }
            }
        });

        global.observations.iter().for_each(|(_, threads)| {
            assert_eq!(threads.iter().sum::<u8>(), 1);
        });

        assert_eq!(
            map.all().values(Order::Ascend).count(),
            global.observations.len()
        );
    });
}

struct Observer<K> {
    thread_count: usize,
    observations: HashMap<K, Vec<u8>>,
}

impl<K> Observer<K>
where
    K: Hash + Eq,
{
    fn new(thread_count: usize) -> Self {
        Self {
            thread_count,
            observations: HashMap::default(),
        }
    }

    fn join<F>(thread_count: usize, run: F) -> Self
    where
        K: Send + Sync,
        F: Fn(u64, &mut Self) + Send + Sync,
    {
        let run = &run;
        crate::sync::thread::scope(move |scope| {
            (0..thread_count)
                .map(|thread_id| {
                    scope.spawn(move || {
                        let mut local = Self::new(thread_count);
                        run(thread_id as u64, &mut local);
                        local
                    })
                })
                .collect::<Vec<_>>()
                .into_iter()
                .map(|handle| handle.join())
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
                .into_iter()
                .collect::<Observer<_>>()
        })
    }

    fn observe(&mut self, thread_id: u64, key: K) {
        self.observations
            .entry(key)
            .or_insert_with(|| vec![0u8; self.thread_count])[thread_id as usize] += 1
    }
}

impl<K> FromIterator<Observer<K>> for Observer<K>
where
    K: Hash + Eq,
{
    fn from_iter<T: IntoIterator<Item = Observer<K>>>(iter: T) -> Self {
        let thread_count = Cell::new(None);
        let mut global = Self::new(0);

        iter.into_iter()
            .flat_map(|observer| {
                match thread_count.get() {
                    None => thread_count.set(Some(observer.thread_count)),
                    Some(thread_count) => {
                        assert_eq!(thread_count, observer.thread_count)
                    }
                }

                observer.observations
            })
            .for_each(|(key, threads)| {
                global
                    .observations
                    .entry(key)
                    .or_insert_with(|| vec![0; thread_count.get().unwrap()])
                    .iter_mut()
                    .zip(threads)
                    .for_each(|(global, local)| *global += local)
            });
        global
    }
}

macro_rules! impl_suite {
    ($module:ident, $owned:ty) => {
        impl_suite!($module, $owned, $owned, |key| key.clone());
    };

    ($module:ident, $owned:ty, $borrowed:ty, $convert:expr) => {
        mod $module {
            use proptest::arbitrary::any;
            use proptest::collection::vec;

            proptest::proptest! {
                #![proptest_config(proptest::test_runner::Config::with_cases(1_000))]

                #[test]
                fn upsert_remove(thread_count in 2usize..=4, keys in vec(any::<$owned>(), 1..=4)) {
                    super::upsert_remove::<$owned, $borrowed, _>(thread_count, keys, $convert);
                }

                #[test]
                fn insert(thread_count in 2usize..=4, keys in vec(any::<$owned>(), 1..=4)) {
                    super::insert::<$owned, $borrowed, _>(thread_count, keys, $convert);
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
impl_suite!(
    slice_non_null,
    crate::key::BoxedSlice<crate::key::NonNull>,
    // HACK: can't name correct lifetime here; it's an
    // anonymous lifetime inside the function...
    &crate::key::Slice<crate::key::NonNull>,
    |key| { unsafe { key.as_slice().extend_lifetime_test_only() } }
);

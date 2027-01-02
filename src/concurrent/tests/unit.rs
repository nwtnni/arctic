use core::convert::Infallible;
use core::ops::ControlFlow;

use crate::ConcurrentMap;
use crate::Order;
use crate::concurrent::value::Arc;
use crate::raw::key::BoxedSlice;
use crate::raw::key::BoxedStr;
use crate::raw::key::NonNull;
use crate::raw::key::Read as _;
use crate::raw::key::Slice;
use crate::raw::key::Str;
use crate::raw::key::Terminated;

#[test]
fn smoke() {
    let map = ConcurrentMap::<BoxedStr<NonNull>, _>::default();
    map.upsert(unsafe { Slice::new_unchecked("abcd") }, 1u64);
    assert_eq!(
        map.get(unsafe { Slice::new_unchecked("abcd") })
            .as_deref()
            .copied(),
        Some(1)
    );
}

#[test]
fn smoke_u64_key() {
    let map = ConcurrentMap::<[u8; 8], _>::default();
    let key = 0xdeadbeefu64.to_be_bytes();
    map.upsert(&key, 1u64);
    assert_eq!(map.get(&key).as_deref().copied(), Some(1));
}

#[test]
fn smoke_value_ref() {
    let values = [0, 1, 2, 3, 4, 5];
    let map = ConcurrentMap::<u64, &u64>::default();

    for (key, value) in values.iter().enumerate() {
        map.upsert(key as u64, value);
    }

    #[expect(clippy::needless_range_loop)]
    for key in 0..values.len() {
        let value = map.get(&(key as u64)).as_deref().copied().unwrap();
        assert!(core::ptr::eq(value, &values[key]));
    }
}

#[test]
fn smoke_value_box() {
    let values = [0, 1, 2, 3, 4, 5];
    let map = ConcurrentMap::<u64, Box<u64>>::default();

    for (key, value) in values.iter().enumerate() {
        map.upsert(key as u64, Box::new(*value));
    }

    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                for key in (0..values.len()).cycle().take(100_000) {
                    let value = map.get(&(key as u64)).as_deref().copied().unwrap();
                    assert_eq!(key, value as usize);
                }
            });
        }
    });

    // TODO: multiple hazards?
    // let a = map.get(3);
    // let b = map.get(5);
    // assert_ne!(a.as_deref(), b.as_deref());

    for key in 0..values.len() {
        let value = map.get(&(key as u64)).as_deref().copied().unwrap();
        assert_eq!(key, value as usize);
    }
}

#[test]
fn smoke_value_arc() {
    let value = Arc::new(8);
    let map = ConcurrentMap::<u64, Arc<u64>>::default();

    for key in 0..8 {
        map.upsert(key, Arc::clone(&value));
    }

    for key in 0..8 {
        let clone = map.get(&key).unwrap();
        // `get` does not increment reference count
        assert_eq!(crate::sync::Arc::strong_count(&*value), 9);
        assert!(core::ptr::eq(&**clone, &**value));
    }

    for clone in map.all().values(Order::Ascend) {
        // `Iterator` impl does increment reference count
        assert_eq!(crate::sync::Arc::strong_count(&*value), 10);
        assert!(core::ptr::eq(&**clone, &**value));
    }

    let all = map.all();
    let mut iter = all.values(Order::Ascend);
    while let Some(clone) = iter.lend() {
        // Lending iterator does not increment reference count
        assert_eq!(crate::sync::Arc::strong_count(&*value), 9);
        assert!(core::ptr::eq(&**clone, &**value));
    }
}

#[test]
fn scan_value() {
    let map = ConcurrentMap::<u64, _>::default();
    let key = 1u64;
    map.upsert(key, 2u64);
    assert_eq!(
        map.range(1u64..=1u64)
            .entries(Order::Ascend)
            .collect::<Vec<_>>(),
        vec![(1, 2)]
    );
}

#[test]
fn scan_node3() {
    insert_all(0u64..3);
}

#[test]
fn scan_node256() {
    insert_all(0u64..256);
}

#[test]
fn scan_gap() {
    let map = insert_all((0u64..512).step_by(2));
    assert_eq!(
        map.range(256u64..=511u64)
            .entries(Order::Ascend)
            .collect::<Vec<_>>(),
        (256..512)
            .step_by(2)
            .map(|key| (key, key / 2))
            .collect::<Vec<_>>()
    );
}

#[test]
fn node3_overwrite() {
    let mut map = ConcurrentMap::<u64, _>::default();

    for value in [1u64, 2, 3] {
        map.upsert(1, value);
        assert_eq!(map.get(&1).as_deref().copied(), Some(value));
    }

    assert_eq!(map.as_sequential().all().entries(Order::Ascend).count(), 1);

    map.as_sequential()
        .all()
        .entries(Order::Ascend)
        .try_fold((), |(), (key, value)| {
            assert_eq!(key, 1);
            assert_eq!(*value, 3);
            ControlFlow::<Infallible>::Continue(())
        });
}

#[test]
fn node3_reverse() {
    insert_all((0u16..3).rev());
}

#[test]
fn node3_full() {
    insert_all(0u16..3);
}

#[test]
fn node3_expand() {
    insert_all(0u16..4);
}

#[test]
fn node15_full() {
    insert_all(0u16..15);
}

#[test]
fn node15_expand() {
    insert_all(0u16..16);
}

#[test]
fn node47_full() {
    insert_all(0u16..47);
}

#[test]
fn node47_expand() {
    insert_all(0u16..61);
}

#[test]
fn node256_full() {
    insert_all(0u16..=255);
}

#[test]
fn range_reverse() {
    let map = ConcurrentMap::<u64, _>::default();

    for key in [5, 1, 4, 3, 2] {
        map.upsert(key, key);
        assert_eq!(map.get(&key).as_deref().copied(), Some(key));
    }

    assert_eq!(
        map.range(2..=4).entries(Order::Descend).collect::<Vec<_>>(),
        vec![(4, 4), (3, 3), (2, 2)]
    );
}

#[test]
fn split_edges() {
    let mut key = (1..100).collect::<Vec<_>>();
    insert_all(core::iter::from_fn(|| {
        if key.is_empty() {
            None
        } else {
            let mut next = key.clone();
            next.push(0);
            key.pop();
            let next = next.into_boxed_slice();
            Some(BoxedSlice::<Terminated<0>>::new(next).unwrap())
        }
    }));
}

#[test]
fn one_long_key() {
    insert_all([BoxedStr::<NonNull>::new("a".repeat(1000)).unwrap()]);
}

#[test]
fn short_key() {
    insert_all([BoxedStr::<NonNull>::new("\n".to_string()).unwrap()]);
}

#[test]
fn two_long_keys() {
    insert_all([
        BoxedStr::<NonNull>::new("a".repeat(1000)).unwrap(),
        BoxedStr::<NonNull>::new("b".repeat(1000)).unwrap(),
    ]);
}

#[test]
fn smoke_key_slice() {
    let keys = ["ad", "abc"];
    let map = ConcurrentMap::<&Str<NonNull>, u64>::new();
    map.insert(Str::new(keys[0]).unwrap(), 0)
        .unwrap_or_else(|(_, _)| panic!());
    map.insert(Str::new(keys[1]).unwrap(), 1)
        .unwrap_or_else(|(_, _)| panic!());

    let temp = "adabc";
    assert_eq!(
        map.get(Str::new(&temp[..2]).unwrap()).as_deref().copied(),
        Some(0)
    );
    assert_eq!(
        map.get(Str::new(&temp[2..]).unwrap()).as_deref().copied(),
        Some(1)
    );
}

#[test]
fn key_slice_long_prefix() {
    let keys = (0..10)
        .map(|i| "a".repeat(100) + &i.to_string())
        .collect::<Vec<_>>();
    let map = ConcurrentMap::<&Slice<NonNull>, u64>::new();
    for (i, key) in keys.iter().enumerate() {
        map.insert(Slice::new(key.as_bytes()).unwrap(), i as u64)
            .unwrap();
    }
    for (i, key) in keys.iter().enumerate() {
        assert_eq!(
            map.get(Slice::new(key.as_bytes()).unwrap())
                .as_deref()
                .copied(),
            Some(i as u64)
        );
    }
}

#[test]
fn insert_duplicate_82007770fb876db856313cebf12be21b9182f16a() {
    let map = ConcurrentMap::<u64, u64>::default();
    map.insert(0u64, 0u64).unwrap();
    map.insert(0u64, 1u64).unwrap_err();
}

fn insert_all<I, K>(iter: I) -> ConcurrentMap<K, u64>
where
    I: IntoIterator<Item = K>,
    K: crate::Key + Clone + Ord + core::fmt::Debug,
    K::Borrowed: Ord,
{
    let mut keys = iter
        .into_iter()
        .enumerate()
        .map(|(index, key)| (key, index as u64))
        .collect::<Vec<_>>();

    let mut map = ConcurrentMap::default();

    for (key, value) in &keys {
        map.upsert(key.as_insert(), *value);
        assert_eq!(map.get(key.borrow()).as_deref().copied(), Some(*value));
    }

    for (key, value) in &keys {
        assert_eq!(map.get(key.borrow()).as_deref().copied(), Some(*value));
    }

    let mut iter = map.as_sequential().all().entries(Order::Ascend);
    let mut count = 0;
    while iter.lend().is_some() {
        count += 1;
    }
    drop(iter);

    assert_eq!(count, keys.len());

    keys.sort_by(|(l, _), (r, _)| l.cmp(r));

    // Sequential iteration
    map.as_sequential()
        .all()
        .entries(Order::Ascend)
        .zip(&keys)
        .for_each(|((lk, lv), (rk, rv))| {
            assert_eq!(lk, *rk);
            assert_eq!(*lv, *rv);
        });

    let Some(((first, _), (last, _))) = keys.first().zip(keys.last()) else {
        return map;
    };

    // Concurrent prefix scan, non-linearizable
    map.prefix(K::Read::from(first.borrow()).common_prefix(K::Read::from(last.borrow())))
        .entries(Order::Descend)
        .zip(keys.iter().rev())
        .for_each(|((lk, lv), (rk, rv))| {
            assert_eq!(lk, *rk);
            assert_eq!(lv, *rv);
        });

    // Concurrent range scan, non-linearizable
    let mut i = 0;
    map.range(first.borrow()..=last.borrow())
        .entries(Order::Descend)
        .zip(keys.iter().rev())
        .for_each(|((lk, lv), (rk, rv))| {
            i += 1;
            assert_eq!(lk, *rk);
            assert_eq!(lv, *rv);
        });
    assert_eq!(i, keys.len());

    map
}

#[test]
fn scan_fold_matches_next() {
    let map = ConcurrentMap::<u64, u64>::default();
    for k in 0u64..128 {
        map.upsert(k * 3, k * 10 + 1);
    }

    for order in [Order::Ascend, Order::Descend] {
        let next_entries: Vec<_> = {
            let range = map.range(30..=300);
            let mut it = range.entries(order);
            let mut out = Vec::new();
            while let Some(item) = it.next() {
                out.push(item);
            }
            out
        };
        let fold_entries = map
            .range(30..=300)
            .entries(order)
            .fold(Vec::new(), |mut acc, item| {
                acc.push(item);
                acc
            });
        assert_eq!(fold_entries, next_entries);

        let next_values: Vec<_> = {
            let range = map.range(30..=300);
            let mut it = range.values(order);
            let mut out = Vec::new();
            while let Some(v) = it.next() {
                out.push(v);
            }
            out
        };
        let fold_values = map
            .range(30..=300)
            .values(order)
            .fold(Vec::new(), |mut acc, v| {
                acc.push(v);
                acc
            });
        assert_eq!(fold_values, next_values);
    }
}

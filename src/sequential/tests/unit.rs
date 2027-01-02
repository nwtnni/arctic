use core::convert::Infallible;
use core::ops::ControlFlow;
use std::rc::Rc;

use crate::Order;
use crate::SequentialMap;
use crate::SequentialSet;
use crate::key::BoxedSlice;
use crate::key::BoxedStr;
use crate::key::NonNull;
use crate::key::Slice;
use crate::key::Str;

#[test]
fn indirect_values_mut() {
    let mut map = SequentialMap::<u64, _>::default();

    for i in 0..1024 {
        map.upsert(i, Box::new(i)).unwrap_err();
    }

    map.all_mut()
        .values_mut(Order::Ascend)
        .try_fold((), |(), value| {
            **value += 1;
            ControlFlow::<Infallible>::Continue(())
        });

    map.all()
        .entries(Order::Descend)
        .try_fold((), |(), (key, value)| {
            assert_eq!(key + 1, **value);
            ControlFlow::<Infallible>::Continue(())
        });
}

#[test]
fn direct_values_mut() {
    let mut map = SequentialMap::<u64, _>::default();

    for i in 0..1024 {
        map.upsert(i, i).unwrap_err();
    }

    map.all_mut()
        .values_mut(Order::Ascend)
        .try_fold((), |(), value| {
            *value += 1;
            ControlFlow::<Infallible>::Continue(())
        });

    map.all()
        .entries(Order::Descend)
        .try_fold((), |(), (key, value)| {
            assert_eq!(key + 1, *value);
            ControlFlow::<Infallible>::Continue(())
        });
}

#[test]
fn smoke_value_arc() {
    use crate::concurrent::value::Arc;
    let mut map = SequentialMap::<u64, Arc<u64>>::new();
    assert!(map.insert(1, Arc::new(42)).is_ok());
    let v = map.get(&1).unwrap();
    assert_eq!(crate::sync::Arc::strong_count(&*v), 1);
    assert_eq!(***v, 42);

    let v = map.get_mut(&1).unwrap();
    *crate::sync::Arc::get_mut(&mut *v).unwrap() += 1;
    assert_eq!(crate::sync::Arc::strong_count(v), 1);
    assert_eq!(crate::sync::Arc::weak_count(v), 0);
    assert_eq!(***v, 43);
}

#[test]
fn smoke_value_rc() {
    let mut map = SequentialMap::<u64, Rc<u64>>::new();
    assert!(map.insert(1, Rc::new(42)).is_ok());
    let v = map.get(&1).unwrap();
    assert_eq!(Rc::strong_count(v), 1);
    assert_eq!(Rc::weak_count(v), 0);
    assert_eq!(**v, 42);

    let v = map.get_mut(&1).unwrap();
    *Rc::get_mut(&mut *v).unwrap() += 1;
    assert_eq!(Rc::strong_count(v), 1);
    assert_eq!(Rc::weak_count(v), 0);
    assert_eq!(**v, 43);
}

#[test]
fn set_insert() {
    let mut set = SequentialSet::<u64>::default();
    assert!(set.insert(5));
    assert!(set.insert(0xdeadbeef));
    assert!(!set.insert(5));
}

#[test]
fn set_contains() {
    let mut set = SequentialSet::<u64>::default();
    assert!(set.insert(0xdeadbeef));
    assert!(set.contains(&0xdeadbeef));
}

#[test]
fn turso_range_24230c111c599daff93a7abc11c5c72b33d0ebfd() {
    // https://github.com/jennyhour/turso-arctic/blob/2c7cbf300adacf8482346d6f927753c9074d8bd7/core/mvcc/database/mod.rs#L88-L111
    const fn turso_row_id(row_id: i64) -> u128 {
        const SIGN: u64 = 1u64.rotate_right(1);

        let table_id = (-1i64) as u64 ^ SIGN;
        ((table_id as u128) << 64) | (((row_id as u64) ^ SIGN) as u128)
    }

    let mut map = SequentialMap::<u128, u64>::default();
    let entries = (0..10u64)
        .map(|index| (turso_row_id(index as i64), index))
        .collect::<Vec<_>>();

    for (row_id, index) in &entries {
        assert!(map.upsert(*row_id, *index).is_err());
    }

    for (row_id, index) in &entries {
        assert_eq!(map.get(row_id), Some(index));
    }

    let prefix = map.range(turso_row_id(5)..=turso_row_id(i64::MAX));
    let values = prefix.values(Order::Ascend).copied().collect::<Vec<_>>();
    assert_eq!(values, (5..10).collect::<Vec<u64>>());
}

#[test]
fn range_to_inclusive_u16() {
    let mut map = SequentialMap::<u16, u64>::new();
    map.insert(0x00_00, 0).unwrap();
    map.insert(0x00_01, 0).unwrap();
    assert_eq!(map.range(..=&[0x00]).entries(Order::Ascend).count(), 0);
    assert_eq!(
        map.range(..=&[0x00, 0x00]).entries(Order::Ascend).count(),
        1,
    );
}

#[test]
fn range_to_inclusive_boxed_slice_non_null() {
    let mut map = SequentialMap::<BoxedSlice<NonNull>, u64>::new();
    map.insert(Slice::new([1, 1].as_slice()).unwrap(), 0)
        .unwrap();
    map.insert(Slice::new([1, 2].as_slice()).unwrap(), 0)
        .unwrap();

    assert_eq!(map.range(..=&[0x01]).entries(Order::Ascend).count(), 0);
    assert_eq!(
        map.range(..=&[0x01, 0x01]).entries(Order::Ascend).count(),
        1,
    );
    assert_eq!(
        map.range(..=&[0x01, 0x01, 0x00])
            .entries(Order::Ascend)
            .count(),
        1,
    );
}

#[test]
fn range_to_inclusive_slice_non_null() {
    let mut map = SequentialMap::<&Slice<NonNull>, u64>::new();
    let a = Slice::<NonNull>::new([1, 1].as_slice()).unwrap();
    let b = Slice::<NonNull>::new([1, 2].as_slice()).unwrap();
    map.insert(a, 0).unwrap();
    map.insert(b, 0).unwrap();

    assert_eq!(map.range(..=&[0x01]).entries(Order::Ascend).count(), 0);
    assert_eq!(
        map.range(..=&[0x01, 0x01]).entries(Order::Ascend).count(),
        1,
    );
    assert_eq!(
        map.range(..=&[0x01, 0x01, 0x00])
            .entries(Order::Ascend)
            .count(),
        1,
    );
}

#[test]
fn range_from_u32() {
    let mut map = SequentialMap::<u32, u64>::new();
    map.insert(0x00_00_00_00, 0).unwrap();
    map.insert(0x00_00_00_01, 0).unwrap();

    assert_eq!(
        map.range(&[0x00, 0x00, 0x00]..)
            .entries(Order::Ascend)
            .count(),
        2,
    );
    assert_eq!(
        map.range(&[0x00, 0x00, 0x00, 0x00]..)
            .entries(Order::Ascend)
            .count(),
        2,
    );
}

#[test]
fn range_from_boxed_str_non_null() {
    let mut map = SequentialMap::<BoxedStr<NonNull>, u64>::new();
    map.insert(Str::new("aa").unwrap(), 0).unwrap();
    map.insert(Str::new("ab").unwrap(), 0).unwrap();

    assert_eq!(map.range("a"..).entries(Order::Ascend).count(), 2);
    assert_eq!(map.range("aa"..).entries(Order::Ascend).count(), 2);
    assert_eq!(map.range("aaa"..).entries(Order::Ascend).count(), 1);
    assert_eq!(map.range("aa\0"..).entries(Order::Ascend).count(), 1);
}

#[test]
fn range_from_str_non_null() {
    let mut map = SequentialMap::<&Str<NonNull>, u64>::new();
    map.insert(Str::<NonNull>::new("aa").unwrap(), 0).unwrap();
    map.insert(Str::<NonNull>::new("ab").unwrap(), 0).unwrap();

    assert_eq!(map.range("a"..).entries(Order::Ascend).count(), 2);
    assert_eq!(map.range("aa"..).entries(Order::Ascend).count(), 2);
    assert_eq!(map.range("aaa"..).entries(Order::Ascend).count(), 1);
    assert_eq!(map.range("aa\0"..).entries(Order::Ascend).count(), 1);
}

#[test]
fn prefix_u32() {
    let mut map = SequentialMap::<u32, u64>::new();
    map.insert(0x00_00_00_01, 0).unwrap();
    map.insert(0x00_00_00_02, 0).unwrap();

    assert_eq!(map.prefix(&[0, 0, 0]).entries(Order::Ascend).count(), 2);
    assert_eq!(map.prefix(&[0, 0, 0, 1]).entries(Order::Ascend).count(), 1);
}

#[test]
fn prefix_boxed_slice_non_null() {
    let mut map = SequentialMap::<BoxedSlice<NonNull>, u64>::new();
    map.insert(Slice::new([].as_slice()).unwrap(), 0).unwrap();
    map.insert(Slice::new([1].as_slice()).unwrap(), 0).unwrap();
    map.insert(Slice::new([1, 1].as_slice()).unwrap(), 0)
        .unwrap();

    assert_eq!(map.prefix(&[]).entries(Order::Ascend).count(), 3);
    assert_eq!(map.prefix(&[0]).entries(Order::Ascend).count(), 0);

    assert_eq!(map.prefix(&[1]).entries(Order::Ascend).count(), 2);
    assert_eq!(map.prefix(&[1, 0]).entries(Order::Ascend).count(), 0);

    assert_eq!(map.prefix(&[1, 1]).entries(Order::Ascend).count(), 1);
    assert_eq!(map.prefix(&[1, 1, 0]).entries(Order::Ascend).count(), 0);
}

#[test]
fn prefix_slice_non_null() {
    let mut map = SequentialMap::<&Slice<NonNull>, u64>::new();
    map.insert(Slice::<NonNull>::new([].as_slice()).unwrap(), 0)
        .unwrap();
    map.insert(Slice::<NonNull>::new([1].as_slice()).unwrap(), 0)
        .unwrap();
    map.insert(Slice::<NonNull>::new([1, 1].as_slice()).unwrap(), 0)
        .unwrap();

    assert_eq!(map.prefix(&[]).entries(Order::Ascend).count(), 3);
    assert_eq!(map.prefix(&[0]).entries(Order::Ascend).count(), 0);

    assert_eq!(map.prefix(&[1]).entries(Order::Ascend).count(), 2);
    assert_eq!(map.prefix(&[1, 0]).entries(Order::Ascend).count(), 0);

    assert_eq!(map.prefix(&[1, 1]).entries(Order::Ascend).count(), 1);
    assert_eq!(map.prefix(&[1, 1, 0]).entries(Order::Ascend).count(), 0);
}

#[test]
fn range_common_prefix_72c2fceda258b00fc2e9d4a805b28e9ad8e8107d() {
    let mut map = SequentialMap::<u64, u64>::new();
    const NEEDLE: u64 = 0xE642_3BB1_ADBB_F000;
    const LOWER: u64 = 0x39_9100;
    const UPPER: u64 = 0xFF29_D24D_7E9A_920D;
    map.insert(NEEDLE, 0).unwrap();
    map.range(LOWER..=UPPER)
        .entries(Order::Ascend)
        .for_each(|(key, value)| {
            assert_eq!(key, NEEDLE);
            assert_eq!(*value, 0);
        })
}

#[test]
#[expect(clippy::reversed_empty_ranges)]
fn range_reversed_bound_31ae57871b7b5789f21d5f9bcb939ae7ccaf945d() {
    let mut map = SequentialMap::<u64, u64>::new();

    for i in 0..64u64 {
        assert!(map.upsert(i, i).is_err());
    }

    assert_eq!(map.range(64..=32).entries(Order::Ascend).count(), 0);
    assert_eq!(map.range(64..=32).entries(Order::Descend).count(), 0);
}

#[test]
fn scan_fold_matches_next() {
    let mut map = SequentialMap::<u64, u64>::new();
    for k in 0u64..128 {
        map.insert(k * 3, k * 10 + 1).unwrap();
    }

    for order in [Order::Ascend, Order::Descend] {
        let next_entries: Vec<(u64, u64)> = {
            let range = map.range(30..=300);
            let mut it = range.entries(order);
            let mut out = Vec::new();
            while let Some((k, &v)) = it.next() {
                out.push((k, v));
            }
            out
        };
        let fold_entries =
            map.range(30..=300)
                .entries(order)
                .fold(Vec::new(), |mut acc, (k, &v)| {
                    acc.push((k, v));
                    acc
                });
        assert_eq!(fold_entries, next_entries);

        let fold_values = map
            .range(30..=300)
            .values(order)
            .fold(Vec::new(), |mut acc, &v| {
                acc.push(v);
                acc
            });
        let expected_values: Vec<u64> = next_entries.iter().map(|&(_, v)| v).collect();
        assert_eq!(fold_values, expected_values);

        let mut_sum = map
            .range_mut(30..=300)
            .entries_mut(order)
            .fold(0u64, |acc, (_, v)| {
                *v += 1;
                acc + *v
            });
        let expected_sum: u64 = expected_values.iter().map(|v| v + 1).sum();
        assert_eq!(mut_sum, expected_sum);

        let mut_val_sum = map
            .range_mut(30..=300)
            .values_mut(order)
            .fold(0u64, |acc, v| {
                *v -= 1;
                acc + *v
            });
        let orig_sum: u64 = expected_values.iter().sum();
        assert_eq!(mut_val_sum, orig_sum);
    }
}

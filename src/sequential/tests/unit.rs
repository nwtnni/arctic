use core::convert::Infallible;
use core::ops::ControlFlow;

use crate::Order;
use crate::SequentialMap;
use crate::SequentialSet;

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

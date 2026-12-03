use core::convert::Infallible;
use core::ops::ControlFlow;
use std::rc::Rc;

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

#![cfg(feature = "proptest")]

use core::borrow::Borrow as _;
use core::convert::Infallible;
use core::fmt::Debug;
use core::ops::ControlFlow;

use arctic::test::Op;
use indexset::BTreeMap;
use indexset::Entry;
use proptest::arbitrary::Arbitrary;
use proptest::prelude::Just;
use proptest::prelude::Strategy as _;
use proptest_state_machine::ReferenceStateMachine;
use proptest_state_machine::StateMachineTest;

macro_rules! impl_suite {
    ($mod:ident, $ty:ident) => {
        mod $mod {
            use super::$ty;

            type NonNullString = arctic::key::BoxedStr<arctic::key::NonNull>;

            proptest_state_machine::prop_state_machine! {
                #[test]
                fn u16_u64(
                    sequential
                    1000
                    =>
                    $ty<u16, u64>
                );

                #[test]
                fn u32_u64(
                    sequential
                    1000
                    =>
                    $ty<u32, u64>
                );

                #[test]
                fn u64_u64(
                    sequential
                    1000
                    =>
                    $ty<u64, u64>
                );

                #[test]
                fn u128_u64(
                    sequential
                    1000
                    =>
                    $ty<u128, u64>
                );

                #[test]
                fn boxed_str_non_null_u64(
                    sequential
                    1000
                    =>
                    $ty<NonNullString, u64>
                );
            }
        }
    };
}

impl_suite!(sequential, Sequential);
impl_suite!(concurrent, Concurrent);

#[derive(Debug, Clone)]
struct Map<K, V>
where
    K: Ord,
{
    map: BTreeMap<K, V>,

    lower: Option<K>,
    upper: Option<K>,
    prev: Option<V>,
}

impl<K, V> ReferenceStateMachine for Map<K, V>
where
    K: Arbitrary + Clone + Debug + Default + Ord + 'static,
    V: Arbitrary + Clone + Debug + 'static,
{
    type State = Self;
    type Transition = Op<K, V>;

    fn init_state() -> proptest::prelude::BoxedStrategy<Self::State> {
        Just(Self {
            map: BTreeMap::new(),
            lower: None,
            upper: None,
            prev: None,
        })
        .boxed()
    }

    fn transitions(_: &Self::State) -> proptest::prelude::BoxedStrategy<Self::Transition> {
        proptest::arbitrary::any::<Op<_, _>>()
    }

    fn apply(mut state: Self::State, transition: &Self::Transition) -> Self::State {
        match transition {
            Op::Upsert(key, value) => {
                let key = key.resolve(&state.map);
                state.lower = Some(key.clone());
                state.prev = state.map.insert(key, value.clone());
            }
            Op::Update(key, value) => {
                let key = key.resolve(&state.map);
                state.lower = Some(key.clone());
                state.prev = match state.map.entry(key) {
                    Entry::Occupied(mut entry) => Some(entry.insert(value.clone())),
                    Entry::Vacant(_) => None,
                }
            }
            Op::Insert(key, value) => {
                let key = key.resolve(&state.map);
                state.lower = Some(key.clone());
                state.prev = match state.map.entry(key) {
                    Entry::Vacant(entry) => {
                        entry.insert(value.clone());
                        None
                    }
                    Entry::Occupied(entry) => Some(entry.get().clone()),
                }
            }
            Op::Remove(key) => {
                let key = key.resolve(&state.map);
                state.lower = Some(key.clone());
                state.prev = state.map.remove(&key);
            }
            Op::Get(key) => {
                let key = key.resolve(&state.map);
                state.lower = Some(key.clone());
                state.prev = state.map.get(&key).cloned();
            }
            Op::Range {
                descend: _,
                lower,
                upper,
            } => {
                let lower = lower.resolve(&state.map);
                let upper = upper.resolve(&state.map);

                state.lower = Some(lower.clone());
                state.upper = Some(upper.clone());
                state.prev = None;
            }
        }

        state
    }
}

struct Sequential<K: arctic::Key, V: arctic::concurrent::Value>(arctic::sequential::Map<K, V>);

impl<K, V> StateMachineTest for Sequential<K, V>
where
    K: arctic::Key + Arbitrary + Clone + Debug + Default + Ord + 'static,
    K::Borrowed: Ord + core::fmt::Debug,
    V: arctic::concurrent::Value + Arbitrary + Clone + Debug + Eq + Send + Sync + 'static,
    V::Borrowed: Debug + PartialEq + PartialEq<V> + Clone,
    for<'a> Option<&'a V::Borrowed>: PartialEq<Option<&'a V>>,
{
    type SystemUnderTest = Self;

    type Reference = Map<K, V>;

    fn init_test(_: &<Self::Reference as ReferenceStateMachine>::State) -> Self::SystemUnderTest {
        Sequential(arctic::sequential::Map::default())
    }

    fn apply(
        mut state: Self::SystemUnderTest,
        expected: &<Self::Reference as ReferenceStateMachine>::State,
        transition: <Self::Reference as ReferenceStateMachine>::Transition,
    ) -> Self::SystemUnderTest {
        match transition {
            Op::Upsert(_, value) => {
                let key = expected.lower.clone().unwrap();
                let upserted = state.0.upsert(K::as_insert(&key), value.clone());
                match upserted {
                    Ok((old, new)) => {
                        assert_eq!(Some(&old), expected.prev.as_ref());
                        assert_eq!(new, &value);
                    }
                    Err(new) => assert_eq!(new, &value),
                }

                assert_eq!(state.0.get(key.borrow()), Some(&value));
            }
            Op::Update(_, value) => {
                let key = expected.lower.clone().unwrap();
                match state.0.update(key.borrow(), value.clone()) {
                    Ok((old, new)) => {
                        assert_eq!(Some(&old), expected.prev.as_ref());
                        assert_eq!(new, &value);
                        assert_eq!(state.0.get(key.borrow()), Some(&value));
                    }
                    Err(new) => {
                        assert!(expected.prev.is_none());
                        assert!(state.0.get(key.borrow()).is_none());
                        assert_eq!(new, value);
                    }
                }
            }
            Op::Insert(_, value) => {
                let key = expected.lower.clone().unwrap();
                match state.0.insert(K::as_insert(&key), value.clone()) {
                    Ok(new) => {
                        assert_eq!(new, &value);
                        assert_eq!(state.0.get(key.borrow()), Some(&value));
                    }
                    Err((old, new)) => {
                        assert_eq!(Some(&*old), expected.prev.as_ref());
                        assert_eq!(new, value);
                        let value = (*old).clone();
                        assert_eq!(
                            state.0.get(key.borrow()).expect("Insert previous is Some"),
                            &value
                        );
                    }
                }
            }
            Op::Remove(_) => {
                let key = expected.lower.clone().unwrap();
                let removed = state.0.remove(K::borrow(&key));
                assert_eq!(removed, expected.prev);
                assert!(state.0.get(key.borrow()).is_none());
            }
            Op::Get(_) => {
                let key = expected.lower.clone().unwrap();
                assert_eq!(state.0.get(key.borrow()), expected.prev.as_ref());
            }
            Op::Range {
                descend,
                lower: _,
                upper: _,
            } => {
                let mut lower = expected.lower.clone().unwrap();
                let mut upper = expected.upper.clone().unwrap();

                if lower > upper {
                    core::mem::swap(&mut lower, &mut upper);
                }

                let actual = state.0.range(lower.borrow()..=upper.borrow());
                let expected = expected.map.range::<K, _>(lower.clone()..=upper.clone());
                let mut expected = if descend {
                    Box::new(expected.rev())
                } else {
                    Box::new(expected) as Box<dyn Iterator<Item = _>>
                };

                macro_rules! compare {
                        () => {
                            |(), (key_actual, value_actual)| {
                                let key_actual: &K::Borrowed = key_actual.borrow();
                                let (key_expected, value_expected) = expected.next().unwrap();
                                assert_eq!(
                                    key_actual,
                                    key_expected.borrow(),
                                    "actual key: {key_actual:x?}, expected key: {key_expected:x?}, lower: {lower:x?}, upper: {upper:x?}",
                                );
                                assert_eq!(
                                    value_actual, value_expected,
                                    "actual value: {value_actual:x?}, expected value: {value_expected:x?}",
                                );
                                ControlFlow::<Infallible>::Continue(())
                            }
                        };
                    }

                if descend {
                    actual
                        .entries(arctic::Order::Descend)
                        .try_fold((), compare!())
                } else {
                    actual
                        .entries(arctic::Order::Ascend)
                        .try_fold((), compare!())
                };

                let next = expected.next();
                assert!(next.is_none(), "Missing entry {next:?}");
            }
        }

        state
    }
}

// Can't cfg trait bound in where clause
#[cfg(feature = "smr-hazard")]
trait Hazard: arctic::concurrent::smr::hazard::Key {}
#[cfg(feature = "smr-hazard")]
impl<K: arctic::concurrent::smr::hazard::Key> Hazard for K {}
#[cfg(not(feature = "smr-hazard"))]
trait Hazard {}
#[cfg(not(feature = "smr-hazard"))]
impl<K> Hazard for K {}

struct Concurrent<
    K: arctic::Key + Hazard,
    V: arctic::concurrent::Value,
    S = cfg_select! {
            feature = "smr-hazard" => {
                ::arctic::concurrent::smr::Hazard::<K, V>
            }
            feature = "smr-epoch" => {
                ::arctic::concurrent::smr::Epoch
            }
            feature = "smr-seize" => {
                ::arctic::concurrent::smr::Seize
            }
            _ => {
                ::arctic::concurrent::smr::NoOp
            }
        },
>(arctic::concurrent::Map<K, V, S>);

impl<K, V> StateMachineTest for Concurrent<K, V>
where
    K: arctic::Key + Hazard + Arbitrary + Clone + Debug + Default + Ord + 'static,
    K::Borrowed: Ord + core::fmt::Debug,
    V: arctic::concurrent::Value + Arbitrary + Clone + Debug + Eq + Send + Sync + 'static,
    V::Borrowed: Debug + PartialEq + PartialEq<V> + Clone,
    for<'a> Option<&'a V::Borrowed>: PartialEq<Option<&'a V>>,
{
    type SystemUnderTest = Self;

    type Reference = Map<K, V>;

    fn init_test(_: &<Self::Reference as ReferenceStateMachine>::State) -> Self::SystemUnderTest {
        Concurrent(arctic::concurrent::Map::default())
    }

    fn apply(
        state: Self::SystemUnderTest,
        expected: &<Self::Reference as ReferenceStateMachine>::State,
        transition: <Self::Reference as ReferenceStateMachine>::Transition,
    ) -> Self::SystemUnderTest {
        match transition {
            Op::Upsert(_, value) => {
                let key = expected.lower.clone().unwrap();
                let upserted = state.0.upsert(K::as_insert(&key), value.clone());
                assert_eq!(upserted.old(), expected.prev.as_ref());
                assert_eq!(upserted.new(), &value);
                drop(upserted);
                assert_eq!(state.0.get(key.borrow()).as_deref(), Some(&value));
            }
            Op::Update(_, value) => {
                let key = expected.lower.clone().unwrap();
                match state.0.update(key.borrow(), value.clone()) {
                    Ok(updated) => {
                        assert_eq!(
                            updated.old(),
                            expected.prev.as_ref().expect("Update previous is Some"),
                        );
                        assert_eq!(updated.new(), &value);
                        drop(updated);
                        assert_eq!(state.0.get(key.borrow()).as_deref(), Some(&value));
                    }
                    Err(new) => {
                        assert_eq!(new, value);
                        assert!(state.0.get(key.borrow()).is_none());
                    }
                }
            }
            Op::Insert(_, value) => {
                let key = expected.lower.clone().unwrap();
                match state.0.insert(K::as_insert(&key), value.clone()) {
                    Ok(new) => {
                        assert_eq!(&*new, &value);
                        assert_eq!(state.0.get(key.borrow()).as_deref(), Some(&value));
                    }
                    Err((old, new)) => {
                        assert_eq!(
                            &*old,
                            expected.prev.as_ref().expect("Insert previous is Some")
                        );
                        assert_eq!(new, value);
                        let value = (*old).clone();
                        drop(old);
                        assert_eq!(
                            state
                                .0
                                .get(key.borrow())
                                .as_deref()
                                .expect("Insert previous is Some"),
                            &value
                        );
                    }
                }
            }
            Op::Remove(_) => {
                let key = expected.lower.clone().unwrap();
                let removed = state.0.remove(K::borrow(&key));
                assert_eq!(removed.as_deref(), expected.prev.as_ref());
                assert!(state.0.get(key.borrow()).is_none());
            }
            Op::Get(_) => {
                let key = expected.lower.clone().unwrap();
                assert_eq!(state.0.get(key.borrow()).as_deref(), expected.prev.as_ref());
            }
            Op::Range {
                descend,
                lower: _,
                upper: _,
            } => {
                let mut lower = expected.lower.clone().unwrap();
                let mut upper = expected.upper.clone().unwrap();

                if lower > upper {
                    core::mem::swap(&mut lower, &mut upper);
                }

                let actual = state.0.range(lower.borrow()..=upper.borrow());
                let expected = expected.map.range::<K, _>(lower.clone()..=upper.clone());
                let mut expected = if descend {
                    Box::new(expected.rev())
                } else {
                    Box::new(expected) as Box<dyn Iterator<Item = _>>
                };

                macro_rules! compare {
                        () => {
                            |(), (key_actual, value_actual)| {
                                let key_actual: &K::Borrowed = key_actual.borrow();
                                let (key_expected, value_expected) = expected.next().unwrap();
                                assert_eq!(
                                    key_actual,
                                    key_expected.borrow(),
                                    "actual key: {key_actual:x?}, expected key: {key_expected:x?}, lower: {lower:x?}, upper: {upper:x?}",
                                );
                                assert_eq!(
                                    value_actual, value_expected,
                                    "actual value: {value_actual:x?}, expected value: {value_expected:x?}",
                                );
                                ControlFlow::<Infallible>::Continue(())
                            }
                        };
                    }

                if descend {
                    actual
                        .entries(arctic::Order::Descend)
                        .try_fold((), compare!())
                } else {
                    actual
                        .entries(arctic::Order::Ascend)
                        .try_fold((), compare!())
                };

                let next = expected.next();
                assert!(next.is_none(), "Missing entry {next:?}");
            }
        }

        state
    }
}

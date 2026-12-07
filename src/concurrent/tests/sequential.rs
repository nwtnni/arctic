use core::borrow::Borrow as _;
use core::convert::Infallible;
use core::fmt::Debug;
use core::ops::ControlFlow;

use proptest::arbitrary::Arbitrary;
use proptest_state_machine::ReferenceStateMachine;
use proptest_state_machine::StateMachineTest;
use proptest_state_machine::prop_state_machine;

use crate::Key;
use crate::Order;
use crate::concurrent::Value;
use crate::key::BoxedSlice;
use crate::key::BoxedStr;
use crate::key::NonNull;
use crate::key::Terminated;
use crate::test::Op;

type BoxedStrNonNull = BoxedStr<NonNull>;
type BoxedSliceTerminatedW = BoxedSlice<Terminated<b'W'>>;

prop_state_machine! {
    #[test]
    fn u16_u64(
        sequential
        1000
        =>
        Concurrent<u16, u64>
    );

    #[test]
    fn u32_u64(
        sequential
        1000
        =>
        Concurrent<u32, u64>
    );

    #[test]
    fn u64_u64(
        sequential
        1000
        =>
        Concurrent<u64, u64>
    );

    #[test]
    fn u128_u64(
        sequential
        1000
        =>
        Concurrent<u128, u64>
    );

    #[test]
    fn boxed_str_non_null_u64(
        sequential
        1000
        =>
        Concurrent<BoxedStrNonNull, u64>
    );

    #[test]
    fn boxed_slice_terminated_f(
        sequential
        1000
        =>
        Concurrent<BoxedSliceTerminatedW, u64>
    );
}

// Can't cfg trait bound in where clause
#[cfg(feature = "smr-hazard")]
trait Hazard: crate::concurrent::smr::hazard::Key {}
#[cfg(feature = "smr-hazard")]
impl<K: crate::concurrent::smr::hazard::Key> Hazard for K {}
#[cfg(not(feature = "smr-hazard"))]
trait Hazard {}
#[cfg(not(feature = "smr-hazard"))]
impl<K> Hazard for K {}

struct Concurrent<
    K: Key + Hazard,
    V: crate::concurrent::Value,
    S = cfg_select! {
            feature = "smr-hazard" => {
                crate::concurrent::smr::Hazard::<K, V>
            }
            feature = "smr-epoch" => {
                crate::concurrent::smr::Epoch
            }
            feature = "smr-seize" => {
                crate::concurrent::smr::Seize
            }
            _ => {
                crate::concurrent::smr::NoOp
            }
        },
>(crate::ConcurrentMap<K, V, S>);

impl<K, V> StateMachineTest for Concurrent<K, V>
where
    K: Key + Hazard + Arbitrary + Clone + Debug + Default + Ord + 'static,
    K::Borrowed: Ord + core::fmt::Debug,
    V: Value + Arbitrary + Clone + Debug + Eq + Send + Sync + 'static,
    V::Borrowed: Debug + PartialEq + PartialEq<V> + Clone,
    for<'a> Option<&'a V::Borrowed>: PartialEq<Option<&'a V>>,
{
    type SystemUnderTest = Self;

    type Reference = crate::test::Map<K, V>;

    fn init_test(_: &<Self::Reference as ReferenceStateMachine>::State) -> Self::SystemUnderTest {
        Concurrent(crate::ConcurrentMap::default())
    }

    fn apply(
        state: Self::SystemUnderTest,
        expected: &<Self::Reference as ReferenceStateMachine>::State,
        transition: <Self::Reference as ReferenceStateMachine>::Transition,
    ) -> Self::SystemUnderTest {
        let mut first = true;
        let resolve = |_: crate::test::Key<K>| {
            if first {
                first = false;
                expected.lower.clone().unwrap()
            } else {
                expected.upper.clone().unwrap()
            }
        };

        match transition.map(resolve) {
            Op::Upsert(key, value) => {
                let upserted = state.0.upsert(K::as_insert(&key), value.clone());
                assert_eq!(upserted.old(), expected.prev.as_ref());
                assert_eq!(upserted.new(), &value);
                drop(upserted);
                assert_eq!(state.0.get(key.borrow()).as_deref(), Some(&value));
            }
            Op::Update(key, value) => match state.0.update(key.borrow(), value.clone()) {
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
            },
            Op::Insert(key, value) => match state.0.insert(K::as_insert(&key), value.clone()) {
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
            },
            Op::Remove(key) => {
                let removed = state.0.remove(K::borrow(&key));
                assert_eq!(removed.as_deref(), expected.prev.as_ref());
                assert!(state.0.get(key.borrow()).is_none());
            }
            Op::Get(key) => {
                assert_eq!(state.0.get(key.borrow()).as_deref(), expected.prev.as_ref());
            }
            Op::Range {
                descend,
                mut lower,
                mut upper,
            } => {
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
                    actual.entries(Order::Descend).try_fold((), compare!())
                } else {
                    actual.entries(Order::Ascend).try_fold((), compare!())
                };

                let next = expected.next();
                assert!(next.is_none(), "Missing entry {next:?}");
            }
        }

        state
    }
}

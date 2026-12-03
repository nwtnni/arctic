use core::alloc::GlobalAlloc;
use core::alloc::Layout;
use core::cell::Cell;
use core::fmt::Debug;
use std::alloc::System;

use proptest::arbitrary::Arbitrary;
use proptest::arbitrary::any;
use proptest::prelude::Strategy as _;
use proptest::prop_oneof;
use proptest::strategy::BoxedStrategy;
use proptest::strategy::Just;

#[derive(Clone, Debug)]
pub enum Op<K, V> {
    Get(K),
    Update(K, V),
    Insert(K, V),
    Upsert(K, V),
    Remove(K),
    Range { descend: bool, lower: K, upper: K },
}

impl<K, V> Op<K, V> {
    pub fn map<F, T>(self, mut resolve: F) -> Op<T, V>
    where
        F: FnMut(K) -> T,
    {
        match self {
            Self::Get(key) => Op::Get(resolve(key)),
            Self::Update(key, value) => Op::Update(resolve(key), value),
            Self::Insert(key, value) => Op::Insert(resolve(key), value),
            Self::Upsert(key, value) => Op::Upsert(resolve(key), value),
            Self::Remove(key) => Op::Remove(resolve(key)),
            Self::Range {
                descend,
                lower,
                upper,
            } => Op::Range {
                descend,
                lower: resolve(lower),
                upper: resolve(upper),
            },
        }
    }
}

impl<K, V> Arbitrary for Op<K, V>
where
    K: Debug + Arbitrary + 'static,
    V: Debug + Arbitrary + 'static,
{
    type Parameters = ();
    type Strategy = proptest::strategy::BoxedStrategy<Self>;

    fn arbitrary_with((): Self::Parameters) -> Self::Strategy {
        any::<OpType>()
            .prop_flat_map(|op| match op {
                OpType::Get => any::<K>().prop_map(Op::Get).boxed(),
                OpType::Update => (any::<K>(), any::<V>())
                    .prop_map(|(key, value)| Op::Update(key, value))
                    .boxed(),
                OpType::Insert => (any::<K>(), any::<V>())
                    .prop_map(|(key, value)| Op::Insert(key, value))
                    .boxed(),
                OpType::Upsert => (any::<K>(), any::<V>())
                    .prop_map(|(key, value)| Op::Upsert(key, value))
                    .boxed(),
                OpType::Remove => any::<K>().prop_map(Op::Remove).boxed(),
                OpType::Range => (any::<bool>(), any::<K>(), any::<K>())
                    .prop_map(|(descend, lower, upper)| Op::Range {
                        descend,
                        lower,
                        upper,
                    })
                    .boxed(),
            })
            .boxed()
    }
}

#[derive(Copy, Clone, Debug)]
pub enum OpType {
    Get,
    Update,
    Insert,
    Upsert,
    Remove,
    Range,
}

impl Arbitrary for OpType {
    type Parameters = ();
    type Strategy = BoxedStrategy<Self>;

    fn arbitrary_with((): Self::Parameters) -> Self::Strategy {
        prop_oneof![
            Just(Self::Get),
            Just(Self::Update),
            Just(Self::Insert),
            Just(Self::Upsert),
            Just(Self::Remove),
            Just(Self::Range),
        ]
        .boxed()
    }
}

#[derive(Clone, Debug)]
pub enum Key<K> {
    Present(proptest::sample::Index),
    Random(K),
}

impl<K> Arbitrary for Key<K>
where
    K: Arbitrary + 'static,
{
    type Parameters = ();
    type Strategy = BoxedStrategy<Self>;

    fn arbitrary_with((): Self::Parameters) -> Self::Strategy {
        prop_oneof! {
            any::<proptest::sample::Index>().prop_map(Key::Present),
            any::<K>().prop_map(Key::Random),
        }
        .boxed()
    }
}

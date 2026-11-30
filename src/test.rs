use core::fmt::Debug;

use proptest::arbitrary::Arbitrary;

#[derive(Clone, Debug)]
pub enum Op<K, V> {
    Upsert(Key<K>, V),
    Update(Key<K>, V),
    Insert(Key<K>, V),
    Remove(Key<K>),
    Get(Key<K>),
    Range {
        descend: bool,
        lower: Key<K>,
        upper: Key<K>,
    },
}

#[derive(Clone, Debug)]
pub enum Key<K> {
    Present(proptest::sample::Index),
    Random(K),
}

impl<K: Clone + Default + Ord> Key<K> {
    pub fn resolve<V>(&self, state: &indexset::BTreeMap<K, V>) -> K {
        match self {
            Self::Present(_) if state.is_empty() => K::default(),
            Self::Present(index) => state
                .get_index(index.index(state.len()))
                .map(|(key, _)| key)
                .cloned()
                .unwrap(),
            Self::Random(key) => key.clone(),
        }
    }
}

impl<K, V> Arbitrary for Op<K, V>
where
    K: Clone + Debug + Default + Arbitrary + Ord + 'static,
    V: Clone + Debug + Arbitrary + 'static,
{
    type Parameters = ();
    type Strategy = proptest::strategy::BoxedStrategy<Self>;

    fn arbitrary_with((): Self::Parameters) -> Self::Strategy {
        use proptest::arbitrary::any;
        use proptest::prelude::Strategy as _;
        use proptest::prop_oneof;
        use proptest::strategy::Just;

        let key = prop_oneof! {
            any::<proptest::sample::Index>().prop_map(Key::Present),
            any::<K>().prop_map(Key::Random),
        };

        prop_oneof![
            10 => key.clone().prop_flat_map(|key| {
                prop_oneof![
                    Just(Op::Get(key.clone())),
                    any::<V>().prop_map({
                        let key = key.clone();
                        move |value| Op::Update(key.clone(), value)
                    }),
                    any::<V>().prop_map({
                        let key = key.clone();
                        move |value| Op::Insert(key.clone(), value)
                    }),
                    any::<V>().prop_map({
                        let key = key.clone();
                        move |value| Op::Upsert(key.clone(), value)
                    }),
                    Just(Op::Remove(key)),
                ]
            }),
            8 => (
                any::<bool>(),
                key.clone(),
                key.clone(),
            )
                .prop_map(|(descend, lower, upper)| {
                    Op::Range {
                        descend,
                        lower,
                        upper,
                    }
                })
        ]
        .boxed()
    }
}

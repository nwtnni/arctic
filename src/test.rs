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

pub struct DebugAllocator;

unsafe impl GlobalAlloc for DebugAllocator {
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        LIVE.set(LIVE.get().update(layout, 1));
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: std::alloc::Layout) {
        LIVE.set(LIVE.get().update(layout, -1));
        unsafe { System.dealloc(ptr, layout) }
    }
}

impl DebugAllocator {
    pub fn snapshot() -> Live {
        LIVE.get()
    }
}

thread_local! {
    static LIVE: Cell<Live> = const {
        Cell::new(Live {
            node_1: 0,
            node_3: 0,
            node_15: 0,
            node_47: 0,
            node_256: 0,
            other: 0,
        })
    };
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Live {
    node_1: i64,
    node_3: i64,
    node_15: i64,
    node_47: i64,
    node_256: i64,
    other: i64,
}

impl Live {
    fn update(mut self, layout: Layout, delta: i64) -> Self {
        let counter = match (layout.size(), layout.align()) {
            (16, 16) => &mut self.node_1,
            (64, 64) => &mut self.node_3,
            (256, 256) => &mut self.node_15,
            (1024, 1024) => &mut self.node_47,
            (4096, 4096) => &mut self.node_256,
            _ => &mut self.other,
        };

        *counter += delta;
        self
    }
}

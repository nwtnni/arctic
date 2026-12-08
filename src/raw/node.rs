//! A node is a partial map from key byte ([`u8`]) to edge ([`crate::raw::Edge`]).
//!
//! Adaptive radix trees use different node representations
//! depending on occupancy to reduce memory overhead. Roughly speaking,
//! each node representation consists of some header metadata and an
//! array of edges. This module implements the various node representations
//! (e.g., [`Node3`], [`Node256`]) and the shared interface they implement ([`Node`]).
//!
//! At runtime, we use [`Type`] to distinguish between representations, and
//! [`Ptr`] as a more performant alternative relative to an enum or
//! `&dyn Node` that fits in 8 bytes (and hence within a [`crate::raw::Edge`]).

use core::cell::Cell;
use core::fmt::Debug;
use core::num::NonZeroU64;
use core::num::NonZeroUsize;
use core::ptr::NonNull;
use core::sync::atomic::Ordering;

mod header;
mod iter;
mod node_1;
mod node_15;
mod node_256;
mod node_3;
mod node_47;
mod node_60;
mod simd;
#[cfg(test)]
mod tests;

pub(crate) use iter::EntryIter;
pub(crate) use iter::KeyIndex;
pub(crate) use iter::KeyIter;
pub(crate) use iter::Lower;
pub(crate) use iter::Upper;
pub(super) use node_1::Node1;
pub(super) use node_3::Node3;

use crate::raw::Edge;
use crate::raw::Smo;
use crate::raw::edge;
use crate::raw::iter::Unbound;
use crate::raw::node::header::Header;
use crate::raw::node::iter::KeyIter1;
use crate::raw::node::iter::KeyIter3;
use crate::raw::node::iter::KeyIter15;
use crate::raw::node::iter::KeyIter47;
use crate::raw::node::iter::KeyIter60;
use crate::raw::node::iter::KeyIter256;
use crate::raw::node::node_15::Node15;
use crate::raw::node::node_47::Node47;
use crate::raw::node::node_60::Node60;
use crate::raw::node::node_256::Node256;
use crate::stat;
use crate::sync::Atomic64;
use crate::sync::Atomic128;
use crate::sync::Convert;

/// A node is a partial mapping from `u8` to [`edge::Raw`].
#[derive(Debug)]
#[repr(C)]
pub(super) struct Node<const CAPACITY: usize, H> {
    pub(super) header: H,
    pub(super) edges: [Atomic128<edge::Raw>; CAPACITY],
}

impl<const CAPACITY: usize, H: Default> Default for Node<CAPACITY, H> {
    fn default() -> Self {
        Self {
            header: H::default(),
            edges: core::array::from_fn(|_| Atomic128::new(edge::Raw::NULL)),
        }
    }
}

impl<const CAPACITY: usize, H: Header> Node<CAPACITY, H> {
    /// Initializes an unsorted iterator over this node's keys.
    #[inline]
    fn keys<L: Lower, U: Upper>(&self, lower: L, upper: U, iter: &mut H::KeyIter) {
        self.header.keys(lower, upper, iter)
    }

    #[inline]
    fn edges(&self) -> &[Atomic128<edge::Raw>] {
        &self.edges
    }

    #[inline]
    fn edges_mut(&mut self) -> &mut [Atomic128<edge::Raw>] {
        &mut self.edges
    }

    #[inline]
    fn get(&self, key: u8) -> Option<u8> {
        self.header.get(key)
    }

    #[inline]
    fn get_or_insert(&self, key: u8) -> Option<u8> {
        self.header.get_or_insert(key)
    }

    /// Freeze this node's header (i.e., its non-edge metadata).
    ///
    /// Returns the number of edges that must be frozen.
    #[inline]
    fn freeze_header(&self) -> usize {
        self.header.freeze()
    }

    #[inline]
    fn min<L: Lower>(&self, lower: L) -> Option<KeyIndex> {
        self.header.min(lower)
    }

    #[inline]
    fn max<U: Upper>(&self, upper: U) -> Option<KeyIndex> {
        self.header.max(upper)
    }
}

fn replace<const CAPACITY: usize, M: edge::Meta, H: Header>(
    // node: &Node<CAPACITY, H>,
    iter: EntryIter,
    meta: M,
    keys: &mut [u8; CAPACITY],
    edges: &mut [Edge<M>; CAPACITY],
) -> (Smo, Edge<M>) {
    // Caller must not call replace if doomed to fail CAS
    validate!(!meta.is_frozen());

    // Can only call replace on nodes
    validate!(!meta.is_value());

    let total = iter.len();
    let len = iter
        .map(|(key, edge)| {
            let edge = unsafe { Edge::from_raw_ref(edge.as_ref()) }.load(Ordering::Relaxed);
            (key, edge)
        })
        .filter(|(_, edge)| !edge.is_null())
        .map(|(key, edge)| (key, edge.unfreeze()))
        .zip(core::iter::zip(&mut *keys, &mut *edges))
        .map(|((key_old, edge_old), (key_new, edge_new))| {
            *key_new = key_old;
            *edge_new = edge_old;
        })
        .count();

    // Note: even though we don't directly access the children,
    // an acquire fence is required to transitively propagate the
    // happens-before relationship:
    //
    // Updater                       Replacer                       Reader
    // store(*value, 7)              load(edge, Relaxed)        ..> load(node3, Acquire)
    //      |                            |                      .       |
    //      | sequenced-before           | sequenced-before     .       | sequenced-before
    //      |                            v                      .       |
    //      |                    ..> fence(Acquire)             .       |
    //      |                    .       | sequenced-before     .       |
    //      |                    . synchronizes-with            . synchronizes-with
    //      v                    .       v                      .       v
    // cas(edge, value, AcqRel) ..   cas(node1, node3, AcqRel) ..   load(edge, Acquire)
    crate::sync::atomic::fence(Ordering::Acquire);

    if len == 0 {
        return (Smo::DeleteNode, Edge::NULL);
    } else if len == 1 && total > 1 {
        let key = keys[0];
        let edge = edges[0];
        if let Some(meta) = meta.try_compress(key, edge.meta()) {
            return (Smo::CompressEdge, edge.with_meta(meta));
        }
    }

    // Heuristic: assume a full node should be expanded
    let new = unsafe {
        Ptr::new_unchecked(
            len == CAPACITY,
            &keys[..len],
            core::mem::transmute::<&[Edge<M>], &[edge::Raw]>(&edges[..len]),
        )
    };
    let edge = Edge::new_node(meta, new);

    (Smo::ReplaceNode, edge)
}

/// Node type discriminant.
#[repr(u8)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Type {
    // NOTE: must be 0 due to `KeyIter` layout
    Node3 = 0,
    Node15 = 1,
    Node47 = if cfg!(feature = "opt-no-node60") {
        2
    } else {
        5
    },
    Node60 = if cfg!(feature = "opt-no-node60") {
        5
    } else {
        2
    },
    Node256 = 3,
    Node1 = 4,
}

impl Type {
    #[inline]
    pub(crate) const unsafe fn new_masked(byte: u8) -> Self {
        unsafe { core::mem::transmute::<u8, Self>(byte & 0b111) }
    }

    #[cfg_attr(not(test), expect(unused))]
    pub(crate) const fn capacity(self) -> usize {
        match self {
            Self::Node1 => node_1::CAPACITY,
            Self::Node3 => node_3::CAPACITY,
            Self::Node15 => node_15::CAPACITY,
            Self::Node47 => node_47::CAPACITY,
            Self::Node60 => node_60::CAPACITY,
            Self::Node256 => node_256::CAPACITY,
        }
    }
}

/// Optimization for branching on node type.
///
/// We use a manual if-else chain instead of a match here because LLVM generates
/// a jump table for the latter. In our experiments, we observe that a jump table
/// in hot loops causes significant slowdowns: the jump table causes more branch
/// mispredictions, and the mispredicted branches cause excess cache coherence
/// traffic for cache lines that would otherwise be untouched.
///
/// We use a macro instead of a function because there is no way to express mutually
/// exclusive closures as parameters. We sometimes need $node3, $node15, $node47, and
/// $node256 to borrow the same data mutably.
macro_rules! dispatch {
    ($type:expr, $node1:expr, $node3:expr, $node15:expr, $node47:expr, $node60:expr, $node256:expr $(,)?) => {{
        use crate::raw::node::Type;

        if cfg!(feature = "opt-no-dispatch") {
            match $type {
                Type::Node1 => $node1,
                Type::Node3 => $node3,
                Type::Node15 => $node15,
                Type::Node47 => $node47,
                Type::Node60 => $node60,
                Type::Node256 => $node256,
            }
        } else {
            let r#type = $type as u8;

            if r#type == 0b100 {
                $node1
            } else {
                let b0 = r#type & 0b01;
                let b1 = r#type & 0b10;

                if b1 == 0 {
                    if b0 == 0 { $node3 } else { $node15 }
                } else {
                    if b0 == 0 {
                        if cfg!(feature = "opt-no-node60") {
                            $node47
                        } else {
                            $node60
                        }
                    } else {
                        $node256
                    }
                }
            }
        }
    }};
}
pub(super) use dispatch;

/// Pointer to a node representation.
///
/// Conceptually the same as the following type:
///
/// ```ignore
/// enum Ptr {
///     Node3(NonNull<Node3>),
///     Node15(NonNull<Node15>),
///     Node47(NonNull<Node47>),
///     Node256(NonNull<Node256>),
/// }
/// ```
///
/// But takes up 8 bytes, is compatible with `ribbit`, and avoids
/// jump tables when dispatching (see [`crate::raw::node::dispatch`]).
#[derive(Copy, Clone, PartialEq, Eq)]
pub(crate) struct Ptr(NonNull<u8>);

impl Ptr {
    const MASK_TYPE: u64 = 0b111;
    const SHIFT_NODE_1: u8 = 56;
    const MASK_NODE_1: u64 = ((1 << 8) - 1) << Self::SHIFT_NODE_1;
    const MASK_PTR: u64 = !(Self::MASK_TYPE | Self::MASK_NODE_1);

    unsafe fn new_unchecked(grow: bool, keys: &[u8], edges: &[edge::Raw]) -> Self {
        validate_eq!(keys.len(), edges.len());

        let len = keys.len();
        let len = if grow { len + 1 } else { len };

        // NOTE: leave room for at least one insert, in the
        // case where a full node header with some null children
        // is replaced and subsequently appended to.
        if len < 3 {
            unsafe {
                Self::new::<Node3, Atomic64<node_3::Header>>(Node3::new_unchecked(keys, edges))
            }
        } else if len < 15 {
            unsafe {
                Self::new::<Node15, Atomic128<node_15::Header>>(Node15::new_unchecked(keys, edges))
            }
        } else if cfg!(feature = "opt-no-node60") && len < 47 {
            unsafe { Self::new::<Node47, node_47::Header>(Node47::new_unchecked(keys, edges)) }
        } else if !cfg!(feature = "opt-no-node60") && len < 60 {
            unsafe { Self::new::<Node60, node_60::Header>(Node60::new_unchecked(keys, edges)) }
        } else {
            unsafe { Self::new::<Node256, node_256::Header>(Node256::new_unchecked(keys, edges)) }
        }
    }

    #[inline]
    pub(super) fn new_node_1(node: Box<Node1>, byte: u8) -> Self {
        Self(unsafe {
            Self::new::<_, node_1::Header>(node).0.map_addr(|addr| {
                validate_eq!(addr.get() & Self::MASK_NODE_1 as usize, 0);
                addr | ((byte as usize) << Self::SHIFT_NODE_1)
            })
        })
    }

    #[inline]
    pub(super) fn new_node_3(node: Box<Node3>) -> Self {
        unsafe { Self::new::<_, Atomic64<node_3::Header>>(node) }
    }

    unsafe fn new<N, H: Header>(node: Box<N>) -> Self {
        // NOTE: we rely on address (usize) <-> u64 conversions here
        const _: () = assert!(size_of::<usize>() == size_of::<u64>());

        Self(
            NonNull::from(Box::leak(node))
                .map_addr(|addr| {
                    validate_eq!(addr.get() & Self::MASK_TYPE as usize, 0);
                    addr | H::TYPE as usize
                })
                .cast::<u8>(),
        )
    }

    #[inline]
    pub(crate) fn r#type(self) -> Type {
        unsafe { core::mem::transmute(self.0.addr().get() as u8 & Self::MASK_TYPE as u8) }
    }
}

impl Convert<NonZeroU64> for Ptr {
    #[inline]
    fn into_raw(self) -> NonZeroU64 {
        unsafe { NonZeroU64::new_unchecked(self.0.expose_provenance().get() as u64) }
    }

    #[inline]
    unsafe fn from_raw_unchecked(raw: NonZeroU64) -> Self {
        Self(unsafe {
            NonNull::with_exposed_provenance(NonZeroUsize::new_unchecked(raw.get() as usize))
        })
    }
}

impl Convert<u64> for Option<Ptr> {
    #[inline]
    fn into_raw(self) -> u64 {
        match self {
            None => 0,
            Some(ptr) => ptr.0.expose_provenance().get() as u64,
        }
    }

    #[inline]
    unsafe fn from_raw_unchecked(raw: u64) -> Self {
        NonZeroUsize::new(raw as usize)
            .map(NonNull::with_exposed_provenance)
            .map(Ptr)
    }
}

/// Reduce dispatch boilerplate for identical branches.
macro_rules! dispatch_all {
    ($ptr:expr, $node_1:expr, $closure:expr) => {
        $ptr.dispatch($node_1, $closure, $closure, $closure, $closure, $closure)
    };
}

/// # Edge metadata independent methods
impl Ptr {
    #[inline]
    pub(crate) unsafe fn get<'g>(self, key: u8) -> Option<&'g Atomic128<edge::Raw>> {
        let (index, edges) = dispatch_all!(
            self,
            |node, byte| {
                let node = unsafe { node.as_ref() };
                let index = (key == byte).then_some(0);
                let edges = node.edges();
                (index, edges)
            },
            |node| {
                let node = unsafe { node.as_ref() };
                let index = node.get(key);
                let edges = node.edges();
                (index, edges)
            }
        );

        let index = index? as usize;
        Some(if_validate!(&edges[index], unsafe {
            edges.get_unchecked(index)
        }))
    }

    #[inline]
    pub(crate) unsafe fn get_or_insert<'g>(self, key: u8) -> Option<&'g Atomic128<edge::Raw>> {
        let (index, edges) = dispatch_all!(
            self,
            |node, byte| {
                let node = unsafe { node.as_ref() };
                let index = (key == byte).then_some(0);
                let edges = node.edges();
                (index, edges)
            },
            |node| {
                let node = unsafe { node.as_ref() };
                let index = node.get_or_insert(key);
                let edges = node.edges();
                (index, edges)
            }
        );

        let index = index? as usize;
        Some(if_validate!(&edges[index], unsafe {
            edges.get_unchecked(index)
        }))
    }

    pub(crate) unsafe fn entries<'g, L: Lower, U: Upper>(
        self,
        sort: bool,
        lower: L,
        upper: U,
    ) -> EntryIter<'g> {
        let (keys, edges) = self.dispatch(
            |node, byte| {
                let node = unsafe { node.as_ref() };
                (KeyIter1::new(lower, upper, byte).into(), node.edges())
            },
            |node| {
                let node = unsafe { node.as_ref() };
                let mut iter = KeyIter3::default();
                node.keys(lower, upper, &mut iter);
                if sort {
                    iter.sort();
                }
                (iter.into(), node.edges())
            },
            |node| {
                let node = unsafe { node.as_ref() };
                let mut iter = Box::new(KeyIter15::default());
                node.keys(lower, upper, &mut iter);
                if sort {
                    iter.sort();
                }
                (iter.into(), node.edges())
            },
            |node| {
                let node = unsafe { node.as_ref() };
                let mut iter = Box::new(KeyIter47::default());
                node.keys(lower, upper, &mut iter);
                (iter.into(), node.edges())
            },
            |node| {
                let node = unsafe { node.as_ref() };
                let mut iter = Box::new(KeyIter60::default());
                node.keys(lower, upper, &mut iter);
                if sort {
                    iter.sort();
                }
                (iter.into(), node.edges())
            },
            |node| {
                let node = unsafe { node.as_ref() };
                let mut iter = KeyIter256::default();
                node.keys(lower, upper, &mut iter);
                (iter.into(), node.edges())
            },
        );

        unsafe { EntryIter::new(keys, edges) }
    }

    pub(crate) unsafe fn entry_or_entries<'g, L: Lower, U: Upper>(
        self,
        sort: bool,
        lower: L,
        upper: U,
    ) -> Result<(u8, NonNull<Atomic128<edge::Raw>>), EntryIter<'g>> {
        // Deduplicate with `entries`?
        let iter = self
            .dispatch(
                |node, byte| {
                    let node = unsafe { node.as_ref() };
                    let iter = KeyIter1::new(lower, upper, byte);
                    match iter.done {
                        false => Ok((byte, NonNull::from(&node.edges[0]))),
                        true => Err((iter.into(), node.edges())),
                    }
                },
                |node| {
                    let node = unsafe { node.as_ref() };
                    let mut iter = KeyIter3::default();
                    node.keys(lower, upper, &mut iter);
                    if sort {
                        iter.sort();
                    }
                    let edges = node.edges();
                    Err((iter.into(), edges))
                },
                |node| {
                    let node = unsafe { node.as_ref() };
                    let mut iter = Box::new(KeyIter15::default());
                    node.keys(lower, upper, &mut iter);
                    if sort {
                        iter.sort();
                    }
                    Err((iter.into(), node.edges()))
                },
                |node| {
                    let node = unsafe { node.as_ref() };
                    let mut iter = Box::new(KeyIter47::default());
                    node.keys(lower, upper, &mut iter);
                    Err((iter.into(), node.edges()))
                },
                |node| {
                    let node = unsafe { node.as_ref() };
                    let mut iter = Box::new(KeyIter60::default());
                    node.keys(lower, upper, &mut iter);
                    if sort {
                        iter.sort();
                    }
                    Err((iter.into(), node.edges()))
                },
                |node| {
                    let node = unsafe { node.as_ref() };
                    let mut iter = KeyIter256::default();
                    node.keys(lower, upper, &mut iter);
                    Err((iter.into(), node.edges()))
                },
            )
            .map_err(|(keys, edges)| unsafe { EntryIter::new(keys, edges) });

        stat::increment(if iter.is_ok() {
            stat::Counter::EntriesOne
        } else {
            stat::Counter::EntriesMany
        });

        iter
    }

    #[expect(unused)]
    pub(crate) fn min<L: Lower>(self, lower: L) -> Option<KeyIndex> {
        dispatch_all!(self, |_, _| todo!(), |node| unsafe {
            node.as_ref().min(lower)
        })
    }

    #[expect(unused)]
    pub(crate) fn max<U: Upper>(self, upper: U) -> Option<KeyIndex> {
        dispatch_all!(self, |_, _| todo!(), |node| unsafe {
            node.as_ref().max(upper)
        })
    }

    /// Deallocate this node.
    ///
    /// # Safety
    ///
    /// Caller must ensure there are no other references to this node.
    pub(crate) unsafe fn deallocate(self) {
        dispatch_all!(
            self,
            |node, _| { drop(unsafe { Box::from_raw(node.as_ptr()) }) },
            |node| drop(unsafe { Box::from_raw(node.as_ptr()) })
        )
    }

    #[inline(always)]
    fn dispatch<N1, N3, N15, N47, N60, N256, T>(
        self,
        node_1: N1,
        node_3: N3,
        node_15: N15,
        node_47: N47,
        node_60: N60,
        node_256: N256,
    ) -> T
    where
        N1: FnOnce(NonNull<Node1>, u8) -> T,
        N3: FnOnce(NonNull<Node3>) -> T,
        N15: FnOnce(NonNull<Node15>) -> T,
        N47: FnOnce(NonNull<Node47>) -> T,
        N60: FnOnce(NonNull<Node60>) -> T,
        N256: FnOnce(NonNull<Node256>) -> T,
    {
        let ptr = self.0.map_addr(|addr| {
            let addr = NonZeroUsize::new(addr.get() & Ptr::MASK_PTR as usize);
            if_validate!(addr.unwrap(), unsafe { addr.unwrap_unchecked() })
        });

        dispatch!(
            self.r#type(),
            node_1(
                ptr.cast(),
                (self.0.addr().get() >> Self::SHIFT_NODE_1) as u8
            ),
            node_3(ptr.cast()),
            node_15(ptr.cast()),
            node_47(ptr.cast()),
            node_60(ptr.cast()),
            node_256(ptr.cast()),
        )
    }
}

/// # Edge metadata dependent methods
impl Ptr {
    pub(crate) unsafe fn len<M: edge::Meta>(self) -> u8 {
        dispatch_all!(
            self,
            |node, _| {
                unsafe { node.as_ref() }
                    .edges()
                    .iter()
                    .map(|raw| unsafe { Edge::<M>::from_raw_ref(raw) })
                    .filter(|edge| !edge.load(Ordering::Relaxed).is_null())
                    .count() as u8
            },
            |node| {
                unsafe { node.as_ref() }
                    .edges()
                    .iter()
                    .map(|raw| unsafe { Edge::<M>::from_raw_ref(raw) })
                    .filter(|edge| !edge.load(Ordering::Relaxed).is_null())
                    .count() as u8
            }
        )
    }

    pub(crate) unsafe fn freeze<M: edge::Meta>(self) {
        dispatch_all!(
            self,
            |node, _| {
                let node = unsafe { node.as_ref() };
                let len = node.freeze_header();
                node.edges()
                    .iter()
                    .take(len)
                    .map(|raw| unsafe { Edge::<M>::from_raw_ref(raw) })
                    .for_each(Edge::freeze)
            },
            |node| {
                let node = unsafe { node.as_ref() };
                let len = node.freeze_header();
                node.edges()
                    .iter()
                    .take(len)
                    .map(|raw| unsafe { Edge::<M>::from_raw_ref(raw) })
                    .for_each(Edge::freeze)
            }
        );
    }

    pub(crate) unsafe fn replace<M: edge::Meta>(self, parent: M) -> (Smo, Edge<M>) {
        // FIXME: avoid KeyIter allocation
        let iter = unsafe {
            self.entries::<Unbound, Unbound>(
                false,
                Unbound::<()>::default(),
                Unbound::<()>::default(),
            )
        };

        dispatch!(
            self.r#type(),
            replace::<_, _, node_1::Header>(iter, parent, &mut [0u8; 1], &mut [Edge::NULL; 1]),
            replace::<_, _, Atomic64<node_3::Header>>(
                iter,
                parent,
                &mut [0u8; 3],
                &mut [Edge::NULL; 3],
            ),
            replace::<_, _, Atomic128<node_15::Header>>(
                iter,
                parent,
                &mut [0u8; 15],
                &mut [Edge::NULL; 15],
            ),
            replace::<_, _, node_47::Header>(iter, parent, &mut [0u8; 47], &mut [Edge::NULL; 47],),
            replace::<_, _, node_60::Header>(iter, parent, &mut [0u8; 60], &mut [Edge::NULL; 60],),
            replace::<_, _, node_256::Header>(
                iter,
                parent,
                &mut [0u8; 256],
                &mut [Edge::NULL; 256],
            ),
        )
    }

    /// Deallocate recursive `Node3`s created by [`crate::raw::Cursor::create_path`].
    /// Does not deallocate the final value.
    ///
    /// # Safety
    ///
    /// Caller must ensure:
    /// - There are no other references to this node.
    /// - This is a `Node3` created by [`crate::raw::Cursor::create_path`].
    pub(crate) unsafe fn deallocate_recursive<M>(self)
    where
        M: edge::Meta,
    {
        // FIXME: Cell shouldn't be necessary
        let next = Cell::new(self);
        let done = Cell::new(false);

        while !done.get() {
            next.get().dispatch(
                |mut node_1, _| {
                    let child =
                        unsafe { Edge::<M>::from_raw_mut(&mut node_1.as_mut().edges_mut()[0]) }
                            .get()
                            .child();

                    drop(unsafe { Box::from_raw(node_1.as_ptr()) });

                    match child {
                        None => unreachable!(),
                        Some(edge::Child::Value(_)) => {
                            done.set(true);
                        }
                        Some(edge::Child::Node(node)) => {
                            next.set(node);
                        }
                    }
                },
                |mut node_3| {
                    // NOTE: relies on `crate::raw::Cursor::create_path` placing new nodes
                    // at the first edge during edge expansion.
                    let child =
                        unsafe { Edge::<M>::from_raw_mut(&mut node_3.as_mut().edges_mut()[0]) }
                            .get()
                            .child();

                    drop(unsafe { Box::from_raw(node_3.as_ptr()) });

                    match child {
                        None => unreachable!(),
                        Some(edge::Child::Value(_)) => {
                            done.set(true);
                        }
                        Some(edge::Child::Node(node)) => {
                            next.set(node);
                        }
                    }
                },
                |_| unreachable!(),
                |_| unreachable!(),
                |_| unreachable!(),
                |_| unreachable!(),
            );
        }
    }
}

impl Debug for Ptr {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Node")
            .field("type", &self.r#type())
            .field(
                "ptr",
                &(self.0.map_addr(|addr| {
                    NonZeroUsize::new(addr.get() & Ptr::MASK_PTR as usize).unwrap()
                })),
            )
            .finish()
    }
}

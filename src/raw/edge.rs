//! An edge is a fat pointer comprising edge compression metadata and child pointer.

mod be;
mod le;
mod slice;
#[cfg(test)]
mod tests;

pub(crate) use be::Be;
pub(crate) use le::Le;
pub(crate) use slice::Slice;

use core::fmt::Debug;
use core::marker::PhantomData;
use core::ptr::NonNull;
use core::sync::atomic::Ordering;

use crate::raw::edge;
use crate::raw::key;
use crate::raw::key::Len as _;
use crate::raw::node;
use crate::raw::node::Node1;
use crate::sync::Atomic128;
use crate::sync::Convert;

/// A fat pointer to a value or a node.
///
/// Generic over [`Meta`] to support different byte orderings depending on key type.
#[derive(Copy, Clone, Default)]
#[repr(transparent)]
pub(crate) struct Edge<M> {
    raw: u128,
    meta: PhantomData<M>,
}

impl<M: Meta> Edge<M> {
    pub(crate) const NULL: Self = Self {
        raw: 0,
        meta: PhantomData,
    };

    const MASK_CHILD: u128 = (1 << 64) - 1;
    const SHIFT_META: usize = 64;

    #[inline]
    pub(crate) fn meta(self) -> M {
        unsafe { M::from_raw_unchecked((self.raw >> Self::SHIFT_META) as u64) }
    }

    #[inline]
    pub(crate) fn with_meta(self, meta: M) -> Self {
        unsafe {
            Self::from_raw_unchecked(
                self.raw & Self::MASK_CHILD | ((meta.into_raw() as u128) << Self::SHIFT_META),
            )
        }
    }

    #[inline]
    fn child_raw(self) -> u64 {
        self.raw as u64
    }

    #[inline]
    pub(super) unsafe fn from_raw_ref(raw: &Atomic128<Raw>) -> &Atomic128<Self> {
        unsafe { core::mem::transmute(raw) }
    }

    #[inline]
    pub(super) unsafe fn from_raw_mut(raw: &mut Atomic128<Raw>) -> &mut Atomic128<Self> {
        unsafe { core::mem::transmute(raw) }
    }

    /// Create an edge with the given metadata and node.
    #[inline]
    pub(super) fn new_node(meta: M, node: node::Ptr) -> Self {
        unsafe {
            Self::from_raw_unchecked(
                ((meta.with_value(false).into_raw() as u128) << Self::SHIFT_META)
                    | Some(node).into_raw() as u128,
            )
        }
    }

    /// Create an edge with the given metadata and value.
    #[inline]
    pub(crate) fn new_value(meta: M, value: u64) -> Self {
        unsafe {
            Self::from_raw_unchecked(
                (meta.with_value(true).into_raw() as u128) << Self::SHIFT_META | value as u128,
            )
        }
    }

    /// Given a pointer to an edge, get a pointer to that edge's value.
    ///
    /// # Safety
    ///
    /// - Caller must ensure `edge` points to an edge with a value child
    /// - Caller must ensure `edge` is not modified while holding the returned pointer
    #[inline]
    pub(crate) unsafe fn as_value_unchecked(edge: NonNull<Atomic128<Self>>) -> NonNull<u64> {
        unsafe {
            validate!(edge.as_ref().load(Ordering::Relaxed).meta().is_value());

            if cfg!(target_endian = "little") {
                edge
            } else {
                edge.byte_add(8)
            }
            .cast::<u64>()
        }
    }

    /// Create a new edge mapping `reader` to `value`, recursively
    /// creating intermediate nodes if necessary.
    ///
    /// Returns the head of the path--the root edge--and the tail--either
    /// `None` if the root edge itself contains the value,
    /// or `Some(tail)` where `tail` is the stable heap-allocated
    /// address of the edge containing the value.
    ///
    /// The tail is currently only used by the sequential map, to
    /// return a direct pointer to newly inserted values without
    /// re-traversing the new path. (The concurrent map never
    /// returns direct pointers.)
    #[inline]
    pub(crate) fn new_path<R>(reader: R, value: u64) -> (Self, Option<NonNull<Atomic128<Self>>>)
    where
        R: key::Read<Edge = M>,
    {
        let edge = reader.get_edge();

        let Some(byte) = reader.get_byte(edge.len()) else {
            // Fast path: remaining bytes fit in one edge
            return (Self::new_value(edge, value), None);
        };

        // Key always fits in one edge
        if R::LEN.is_some_and(|len| len <= <M as edge::Meta>::Len::MAX.into()) {
            validate!(false);
            unsafe { core::hint::unreachable_unchecked() }
        }

        // Key fits in one edge except at root
        if R::LEN.is_some_and(|len| len == R::Len::BYTE + <M as edge::Meta>::Len::MAX.into()) {
            crate::cold();
        }

        // Slow path: allocate recursive path of Node1s
        let (head, tail) = Node1::new_path(
            edge,
            byte,
            reader.suffix(R::Len::BYTE + edge.len().into()),
            value,
        );
        (head, Some(tail))
    }

    /// Freeze `edge` by atomically setting its frozen bit.
    #[inline]
    pub(crate) fn freeze(edge: &Atomic128<Self>) {
        let mut old = edge.load(Ordering::Relaxed);

        while !old.meta().is_frozen() {
            match edge.compare_exchange(
                old,
                old.with_meta(old.meta().with_frozen(true)),
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(conflict) => old = conflict,
            }
        }
    }

    /// Return `true` if this edge has no child.
    #[inline]
    pub(crate) fn is_null(self) -> bool {
        let null = self.unfreeze().raw == Self::NULL.raw;
        validate!(
            null || self.meta().is_value() || self.child_raw() > 0,
            "Edge must be null, a value, or a node"
        );
        null
    }

    /// Return `Some(node)` if this edge has a node child.
    #[inline]
    pub(crate) fn as_node(self) -> Option<node::Ptr> {
        if self.meta().is_value() {
            return None;
        }

        unsafe { Option::<node::Ptr>::from_raw_unchecked(self.child_raw()) }
    }

    /// Return `Some(child)` if this edge has a child.
    #[inline]
    pub(crate) fn child(self) -> Option<Child> {
        let raw = self.child_raw();
        if self.meta().is_value() {
            Some(Child::Value(raw))
        } else {
            unsafe { Option::<node::Ptr>::from_raw_unchecked(raw) }.map(Child::Node)
        }
    }

    /// Clear the frozen bit from this edge.
    #[inline]
    pub(super) fn unfreeze(self) -> Self {
        self.with_meta(self.meta().with_frozen(false))
    }

    /// Erase this edge's metadata type.
    #[inline]
    pub(super) fn erase(self) -> Raw {
        Raw(self.raw)
    }
}

impl<M: Copy> Convert<u128> for Edge<M> {
    #[inline]
    fn into_raw(self) -> u128 {
        self.raw
    }

    #[inline]
    unsafe fn from_raw_unchecked(raw: u128) -> Self {
        Self {
            raw,
            meta: PhantomData,
        }
    }
}

impl<M> Debug for Edge<M>
where
    M: Meta + core::fmt::Debug,
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let mut debug = f.debug_struct("Edge");

        debug.field("meta", &self.meta());
        debug.field("data", &self.child());

        debug.finish()
    }
}

/// An edge with its metadata type erased.
///
/// Used to reduce code generation, as most node logic is independent of the edge type.
#[derive(Copy, Clone, Debug)]
pub(crate) struct Raw(u128);

impl Raw {
    pub(crate) const NULL: Self = Self(0);
}

impl crate::sync::Convert<u128> for Raw {
    #[inline]
    fn into_raw(self) -> u128 {
        self.0
    }

    #[inline]
    unsafe fn from_raw_unchecked(raw: u128) -> Self {
        Self(raw)
    }
}

/// Edge compression and child pointer metadata.
pub(crate) trait Meta:
    core::fmt::Debug + Ord + IntoIterator<Item = u8> + Sized + Convert<u64>
{
    /// Null edge with no compressed edge bytes or child
    const NULL: Self;

    /// Representation of compressed edge byte length.
    type Len: key::Len;

    /// Whether the child pointer is a value.
    fn is_value(self) -> bool;

    /// Whether this edge is frozen.
    fn is_frozen(self) -> bool;

    /// The length of compressed edge bytes.
    fn len(self) -> Self::Len;

    /// Returns the compressed edge byte at the given index.
    fn get(self, index: Self::Len) -> Option<u8>;

    /// Indicate whether this is a value.
    fn with_value(self, value: bool) -> Self;

    /// Indicate whether this edge is frozen.
    fn with_frozen(self, frozen: bool) -> Self;

    /// Try to join two edges into one.
    ///
    /// Returns `None` if edge cannot hold all bytes.
    fn try_compress(self, byte: u8, child: Self) -> Option<Self>;

    /// Try to split one edge into two.
    ///
    /// Returns `None` if `index` is greater or equal to the edge length.
    fn try_expand(self, index: Self::Len) -> Option<(Self, u8, Self)>;
}

/// Non-null child of an edge.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Child {
    Node(node::Ptr),
    Value(u64),
}

//! Support for borrowed dynamically sized `&[u8]` keys.

use core::ffi::CStr;
use core::fmt::Debug;
use core::marker::PhantomData;

use crate::key::ScanFrom;
use crate::raw::edge;
use crate::raw::edge::Meta as _;
use crate::raw::key;
use crate::raw::key::Len as _;
use crate::raw::key::Read as _;
use crate::raw::key::Terminated;
use crate::raw::key::len::Byte;
use crate::raw::key::r#unsized;
use crate::raw::key::r#unsized::Terminate;
use crate::raw::key::r#unsized::boxed_slice::BoxedSlice;

/// # Safety
///
/// Implementer must guarantee that `Raw` is unsized
/// and repr(transparent) with `[u8]`.
pub unsafe trait Raw: 'static + AsRef<[u8]> + Debug {
    #[expect(clippy::wrong_self_convention)]
    fn into_boxed(&self) -> Box<Self>;
}
unsafe impl Raw for [u8] {
    #[inline]
    fn into_boxed(&self) -> Box<Self> {
        Box::from(self)
    }
}
unsafe impl Raw for str {
    #[inline]
    fn into_boxed(&self) -> Box<Self> {
        Box::from(self)
    }
}

/// A borrowed, dynamically sized key that satisfies an [`Invariant`][crate::key::unsized::Invariant].
#[repr(transparent)]
#[derive(Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub struct Slice<I, R: ?Sized = [u8]> {
    invariant: PhantomData<I>,
    raw: R,
}

impl<I, R> Slice<I, R>
where
    I: r#unsized::Invariant,
    R: ?Sized + Raw,
{
    /// Construct a slice after validating.
    ///
    /// Returns `Ok` if the input `key` satisfies the invariant.
    pub fn new(key: &R) -> Result<&Self, I::Error> {
        I::validate(key.as_ref())?;
        // Invariants checked above
        Ok(unsafe { Self::new_unchecked(key) })
    }
}

impl<I, R: ?Sized> Slice<I, R> {
    /// # Safety
    ///
    /// Caller must ensure `key` upholds invariants, i.e., `I::validate(key)` would return `Ok`.
    #[inline]
    pub const unsafe fn new_unchecked(key: &R) -> &Self {
        unsafe { core::mem::transmute::<&R, &Self>(key) }
    }

    /// Get a reference to the underlying buffer.
    #[doc(hidden)]
    #[inline]
    pub const fn as_raw(&self) -> &R {
        &self.raw
    }

    #[cfg(all(test, feature = "proptest"))]
    pub(crate) unsafe fn extend_lifetime_test_only(&self) -> &'static Slice<I, R> {
        unsafe { core::mem::transmute::<&Slice<I, R>, &'static Slice<I, R>>(self) }
    }
}

impl<I> Slice<I, str> {
    /// Get a reference to the underlying `str`.
    #[inline]
    pub const fn as_str(&self) -> &str {
        self.as_raw()
    }
}

impl<I> Slice<I, [u8]> {
    /// Get a reference to the underlying `[u8]`.
    #[inline]
    pub const fn as_bytes(&self) -> &[u8] {
        self.as_raw()
    }
}

impl<I, R: ?Sized> AsRef<R> for Slice<I, R> {
    #[inline]
    fn as_ref(&self) -> &R {
        self.as_raw()
    }
}

impl<I, R> ToOwned for Slice<I, R>
where
    R: ?Sized + Raw,
{
    type Owned = BoxedSlice<I, R>;
    fn to_owned(&self) -> Self::Owned {
        unsafe { BoxedSlice::new_unchecked(self.as_raw().into_boxed()) }
    }
}

impl<'a> From<&'a CStr> for &'a Slice<Terminated<0>, [u8]> {
    fn from(str: &'a CStr) -> Self {
        // SAFETY: `CStr` is null terminated
        unsafe { Slice::new_unchecked(str.to_bytes_with_nul()) }
    }
}

impl<'a, R> Default for &'a Slice<key::NonNull, R>
where
    R: ?Sized + Raw,
    &'a R: Default,
{
    fn default() -> Self {
        unsafe { Slice::new_unchecked(<&'a R>::default()) }
    }
}

impl<'a, I, R> crate::Key for &'a Slice<I, R>
where
    I: r#unsized::Invariant,
    R: ?Sized + Raw,
{
    type Borrowed = Slice<I, R>;

    type Insert<'k>
        = &'a Slice<I, R>
    where
        Self: 'k;

    type Read<'k> = Reader<'k, I::Terminate>;
    type Write = Writer<I>;
    type Edge = edge::Slice<I::Terminate>;
    type Len = Byte;

    fn as_insert(&self) -> Self::Insert<'_> {
        self
    }

    fn insert_as_read<'k>(insert: Self::Insert<'k>) -> Self::Read<'k>
    where
        Self: 'k,
    {
        Self::Read::from(insert)
    }

    fn insert_to_key<'k>(insert: Self::Insert<'k>) -> Self
    where
        Self: 'k,
    {
        insert
    }

    unsafe fn write_as_insert<'k>(writer: &'k Self::Write) -> Self::Insert<'k>
    where
        Self: 'k,
    {
        unsafe { writer.as_slice_unchecked() }
    }
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Reader<'k, T>(pub(crate) r#unsized::boxed_slice::Reader<'k, T>);

impl<'k, I, R> From<&'k Slice<I, R>> for Reader<'k, I::Terminate>
where
    I: r#unsized::Invariant,
    R: ?Sized + Raw,
{
    #[inline]
    fn from(key: &'k Slice<I, R>) -> Self {
        Self(r#unsized::boxed_slice::Reader::from(key))
    }
}

impl<'k, T: Terminate> ScanFrom<&'k [u8]> for Reader<'k, T> {
    #[inline]
    fn scan_from(key: &'k [u8]) -> Self {
        Self(r#unsized::boxed_slice::Reader::new_prefix(key))
    }
}

impl<'k, I, R> ScanFrom<&'k Slice<I, R>> for Reader<'k, I::Terminate>
where
    I: r#unsized::Invariant,
    R: ?Sized + Raw,
{
    #[inline]
    fn scan_from(key: &'k Slice<I, R>) -> Self {
        Self::scan_from(key.as_raw().as_ref())
    }
}

impl<'k, const N: usize, T: Terminate> ScanFrom<&'k [u8; N]> for Reader<'k, T> {
    #[inline]
    fn scan_from(key: &'k [u8; N]) -> Self {
        Self::scan_from(key.as_slice())
    }
}

impl<'k, T: Terminate> ScanFrom<&'k str> for Reader<'k, T> {
    #[inline]
    fn scan_from(key: &'k str) -> Self {
        Self::scan_from(key.as_bytes())
    }
}

impl<T: Terminate> key::Read for Reader<'_, T> {
    const LEN: Option<Byte> = None;

    type Edge = edge::Slice<T>;
    type Len = Byte;

    fn len(&self) -> Self::Len {
        self.0.len()
    }

    fn get_edge(&self) -> Self::Edge {
        edge::Slice::new(
            self.0.as_non_null(),
            self.0
                .len_slice()
                .min_byte(<Self::Edge as edge::Meta>::Len::MAX),
        )
        .with_terminate(T::new(
            self.0.terminate.get()
                && self.0.len_slice() < <Self::Edge as edge::Meta>::Len::MAX.into(),
        ))
    }

    fn get_byte(&self, index: <Self::Edge as edge::Meta>::Len) -> Option<u8> {
        self.0.get_byte(index.bytes())
    }

    #[inline]
    fn is_terminator(byte: u8) -> bool {
        T::is_terminator(byte)
    }

    fn match_exact(
        &self,
        meta: Self::Edge,
    ) -> Result<<Self::Edge as edge::Meta>::Len, <Self::Edge as edge::Meta>::Len> {
        let len = self.match_prefix(meta);

        let terminate = self.0.terminate.get()
            && Byte::from(len) == self.0.len_slice()
            && len == meta.len_slice()
            && meta.is_terminate();

        let len = len + unsafe { Byte::new_unchecked(terminate as usize) };
        if len >= meta.len() { Ok(len) } else { Err(len) }
    }

    fn match_prefix(&self, meta: edge::Slice<T>) -> <Self::Edge as edge::Meta>::Len {
        let len = Byte::new(r#unsized::common_prefix(self.0.as_slice(), unsafe {
            meta.as_slice()
        }));

        unsafe { Byte::new_unchecked(len.bytes()) }
    }

    #[inline]
    fn prefix(self, end: Byte) -> Self {
        Self(self.0.prefix(end))
    }

    #[inline]
    fn suffix(self, start: Byte) -> Self {
        Self(self.0.suffix(start))
    }

    #[inline]
    fn common_prefix(self, other: Self) -> Self {
        Self(self.0.common_prefix(other.0))
    }
}

#[doc(hidden)]
#[derive(Clone, Default, Debug)]
pub struct Writer<I: r#unsized::Invariant> {
    last: edge::Slice<I::Terminate>,
    len: Byte,
}

impl<I: r#unsized::Invariant> Writer<I> {
    unsafe fn as_slice_unchecked<'a, R: ?Sized>(&self) -> &'a Slice<I, R> {
        let len_total = self.len.bytes() - <I::Terminate as Terminate>::TRUE.get() as usize;
        let len_suffix = self.last.len_slice().bytes();

        validate!(len_total >= len_suffix);

        let raw = unsafe {
            core::slice::from_raw_parts(
                // NOTE: requires provenance of original slice
                self.last.as_ptr().byte_sub(len_total - len_suffix),
                len_total,
            )
        };
        unsafe { Slice::<I, R>::new_unchecked(core::mem::transmute_copy::<&[u8], &R>(&raw)) }
    }
}

impl<I: r#unsized::Invariant> key::Write<Reader<'_, I::Terminate>> for Writer<I> {
    type Len = Byte;

    fn new(prefix: Reader<'_, I::Terminate>, edge: edge::Slice<I::Terminate>) -> (Self, Self::Len) {
        let len = prefix.len() + edge.len().into();
        (Writer { last: edge, len }, len)
    }

    fn replace(
        &mut self,
        start: Self::Len,
        byte: u8,
        edge: edge::Slice<I::Terminate>,
    ) -> Self::Len {
        validate!(start <= self.len);
        validate!(
            !edge.is_value()
                || (I::Terminate::is_terminator(byte)
                    && Self::Len::from(edge.len()) == Self::Len::ZERO
                    && !edge.is_terminate())
                || edge.is_terminate()
        );
        self.len = start + Byte::BYTE + edge.len().into();
        self.last = edge;
        self.len
    }
}

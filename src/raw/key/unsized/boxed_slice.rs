//! Support for owned dynamically sized keys ([`Vec<u8>`], [`Box<[u8]>`][Box]).

use core::borrow::Borrow;
use core::fmt::Debug;
use core::marker::PhantomData;
use core::ops::Deref;
use core::ptr::NonNull;
use std::ffi::CString;

use crate::Key;
use crate::key::ScanFrom;
use crate::raw::edge;
use crate::raw::edge::Meta as _;
use crate::raw::key;
use crate::raw::key::Len as _;
use crate::raw::key::Read as _;
use crate::raw::key::Terminated;
use crate::raw::key::len::Bit;
use crate::raw::key::len::Byte;
use crate::raw::key::r#unsized;
use crate::raw::key::r#unsized::Terminate;
use crate::raw::key::r#unsized::slice::Slice;
use crate::sync::Convert as _;

/// An owned, dynamically sized key that satisfies an [`Invariant`][crate::key::unsized::Invariant].
#[repr(transparent)]
#[derive(Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub struct BoxedSlice<I, R: ?Sized = [u8]> {
    invariant: PhantomData<I>,
    raw: Box<R>,
}

impl<I, R: ?Sized> Clone for BoxedSlice<I, R>
where
    Box<R>: Clone,
{
    #[inline]
    fn clone(&self) -> Self {
        Self {
            invariant: PhantomData,
            raw: self.raw.clone(),
        }
    }
}

impl<R: ?Sized> Default for BoxedSlice<key::NonNull, R>
where
    Box<R>: Default,
{
    fn default() -> Self {
        Self {
            invariant: PhantomData,
            raw: Default::default(),
        }
    }
}

impl<const TERMINATOR: u8> Default for BoxedSlice<key::Terminated<TERMINATOR>, [u8]> {
    fn default() -> Self {
        Self {
            invariant: PhantomData,
            raw: Box::from([TERMINATOR].as_slice()),
        }
    }
}

impl<I, R> BoxedSlice<I, R>
where
    I: r#unsized::Invariant,
    R: ?Sized + r#unsized::slice::Raw,
{
    /// Construct a boxed slice after validating.
    ///
    /// Returns `Ok` if the input boxed slice satisfies the invariant.
    #[inline]
    pub fn new(key: impl Into<Box<R>>) -> Result<Self, (Box<R>, I::Error)> {
        let key = key.into();
        match Slice::<I, R>::new(&key) {
            Ok(_) => Ok(unsafe { Self::new_unchecked(key) }),
            Err(error) => Err((key, error)),
        }
    }
}

impl<I, R: ?Sized> BoxedSlice<I, R> {
    /// Construct a boxed slice without validating.
    ///
    /// # SAFETY
    ///
    /// Caller must guarantee that `raw` satisfies the invariant, i.e.,
    /// `I::validate(key)` would return `Ok(())`.
    #[inline]
    pub const unsafe fn new_unchecked(key: Box<R>) -> Self {
        Self {
            invariant: PhantomData,
            raw: key,
        }
    }

    /// Get a borrowed [`Slice`] that preserves the invariant.
    #[inline]
    pub const fn as_slice(&self) -> &Slice<I, R> {
        unsafe { Slice::new_unchecked(&self.raw) }
    }

    /// Get an owned boxed slice.
    #[inline]
    pub fn into_boxed_slice(self) -> Box<R> {
        self.raw
    }
}

impl<I, R: ?Sized> Deref for BoxedSlice<I, R> {
    type Target = Slice<I, R>;
    #[inline]
    fn deref(&self) -> &Self::Target {
        self.as_slice()
    }
}

impl<I, R: ?Sized> Borrow<Slice<I, R>> for BoxedSlice<I, R> {
    #[inline]
    fn borrow(&self) -> &Slice<I, R> {
        self.as_slice()
    }
}

impl<I, R: ?Sized> AsRef<Slice<I, R>> for BoxedSlice<I, R> {
    #[inline]
    fn as_ref(&self) -> &Slice<I, R> {
        self.as_slice()
    }
}

impl From<CString> for BoxedSlice<Terminated<0>, [u8]> {
    fn from(string: CString) -> Self {
        // SAFETY: `CString` is null terminated
        unsafe { Self::new_unchecked(string.into_bytes_with_nul().into_boxed_slice()) }
    }
}

impl<I, R> Key for BoxedSlice<I, R>
where
    I: r#unsized::Invariant,
    R: ?Sized + r#unsized::slice::Raw,
{
    type Read<'k> = Reader<'k, I::Terminate>;
    type Write = Writer;
    type Borrowed = Slice<I, R>;
    type Insert<'k> = &'k Slice<I, R>;
    type Edge = edge::Le;
    type Len = Byte;

    #[inline]
    fn as_insert(&self) -> Self::Insert<'_> {
        self.as_slice()
    }

    #[inline]
    fn insert_as_read<'k>(insert: Self::Insert<'k>) -> Self::Read<'k>
    where
        Self: 'k,
    {
        Reader::from(insert)
    }

    #[inline]
    fn insert_to_key<'k>(insert: Self::Insert<'k>) -> Self
    where
        Self: 'k,
    {
        insert.to_owned()
    }

    #[inline]
    unsafe fn write_as_insert<'k>(writer: &'k Self::Write) -> Self::Insert<'k>
    where
        Self: 'k,
    {
        unsafe { writer.as_slice_unchecked() }
    }
}

impl<'k, I, R> From<&'k Slice<I, R>> for Reader<'k, I::Terminate>
where
    I: r#unsized::Invariant,
    R: ?Sized + r#unsized::slice::Raw,
{
    #[inline]
    fn from(slice: &'k Slice<I, R>) -> Self {
        let slice = slice.as_raw().as_ref();
        Self {
            terminate: I::Terminate::TRUE,
            ..Self::new_prefix(slice)
        }
    }
}

impl<'k, T: Terminate> ScanFrom<&'k [u8]> for Reader<'k, T> {
    #[inline]
    fn scan_from(key: &'k [u8]) -> Self {
        Reader::new_prefix(key)
    }
}

impl<'k, I, R> ScanFrom<&'k Slice<I, R>> for Reader<'k, I::Terminate>
where
    I: r#unsized::Invariant,
    R: ?Sized + r#unsized::slice::Raw,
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

#[derive(Copy, Clone)]
pub struct Reader<'k, T> {
    // Not using slices in order to preserve the
    // pointer provenance of the original slice for
    // `crate::raw::key::slice::Writer` and `crate::raw::edge::Slice`.
    ptr: NonNull<u8>,
    pub(crate) len: usize,
    pub(super) terminate: T,
    slice: PhantomData<&'k [u8]>,
}

impl<T> core::fmt::Debug for Reader<'_, T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.as_slice().fmt(f)
    }
}

impl<'k, T: Default> Reader<'k, T> {
    #[inline]
    pub(crate) fn new_prefix(prefix: &'k [u8]) -> Self {
        Self {
            ptr: NonNull::from(prefix).cast::<u8>(),
            len: prefix.len(),
            terminate: T::default(),
            slice: PhantomData,
        }
    }
}

#[expect(private_bounds)]
impl<'k, T: Terminate> Reader<'k, T> {
    #[inline]
    pub(crate) fn get_byte(&self, index: usize) -> Option<u8> {
        if let Some(byte) = self.as_slice().get(index) {
            return Some(*byte);
        }

        (self.terminate.get() && index == self.len).then_some(0)
    }
}

impl<'k, T> Reader<'k, T> {
    #[inline]
    pub(crate) fn as_slice(&self) -> &'k [u8] {
        // SAFETY: `self.ptr` and `self.len` form a valid slice for lifetime 'k
        unsafe { &*core::ptr::slice_from_raw_parts(self.ptr.as_ptr().cast_const(), self.len) }
    }

    #[inline]
    pub(super) fn as_non_null(&self) -> NonNull<u8> {
        self.ptr
    }

    #[inline]
    pub(super) fn len_slice(&self) -> Byte {
        Byte::new(self.len)
    }
}

impl<T: Default> Default for Reader<'_, T> {
    #[inline]
    fn default() -> Self {
        Self::new_prefix(&[])
    }
}

impl<T: PartialEq> PartialEq for Reader<'_, T> {
    fn eq(&self, other: &Self) -> bool {
        self.as_slice() == other.as_slice() && self.terminate == other.terminate
    }
}

impl<T: Eq> Eq for Reader<'_, T> {}

impl<T: Terminate> key::Read for Reader<'_, T> {
    const LEN: Option<Self::Len> = None;
    type Edge = edge::Le;
    type Len = Byte;

    #[inline]
    fn len(&self) -> Self::Len {
        Byte::new(self.len + self.terminate.get() as usize)
    }

    #[inline]
    fn get_edge(&self) -> Self::Edge {
        let len = self.len().min_bit(<Self::Edge as edge::Meta>::Len::MAX);
        edge::Le::new(r#unsized::read_u64(self.as_slice()), len)
    }

    #[inline]
    fn get_byte(&self, index: <Self::Edge as edge::Meta>::Len) -> Option<u8> {
        self.get_byte(index.bytes())
    }

    #[inline]
    fn is_terminator(byte: u8) -> bool {
        T::is_terminator(byte)
    }

    #[inline]
    fn match_exact(
        &self,
        edge: Self::Edge,
    ) -> Result<<Self::Edge as edge::Meta>::Len, <Self::Edge as edge::Meta>::Len> {
        let len_match =
            (edge.into_raw() ^ r#unsized::read_u64(self.as_slice())).trailing_zeros() as u8;
        let len_edge = edge.len();
        if len_match >= len_edge.into_u8() {
            Ok(len_edge)
        } else {
            Err(Bit::new_masked(len_match))
        }
    }

    #[inline]
    fn match_prefix(&self, edge: Self::Edge) -> <Self::Edge as edge::Meta>::Len {
        Bit::new_masked(
            ((edge.into_raw() ^ r#unsized::read_u64(self.as_slice())).trailing_zeros() as u8)
                .min(edge.len_slice::<T>().into_u8()),
        )
    }

    #[inline]
    fn prefix(self, end: Self::Len) -> Self {
        validate!(end <= self.len());
        let end = end.bytes();

        Self {
            ptr: self.ptr,
            len: self.len.min(end),
            terminate: T::new(self.terminate.get() && (end > self.len)),
            slice: PhantomData,
        }
    }

    #[inline]
    fn suffix(self, start: Self::Len) -> Self {
        validate!(start <= self.len());
        let start = start.bytes();
        let offset = self.len.min(start);

        Self {
            len: self.len - offset,
            // NOTE: slice key implementation requires us to preserve the
            // `self.slice` pointer, even if the slice is empty.
            ptr: unsafe { self.ptr.byte_add(offset) },
            terminate: T::new(self.terminate.get() && (start <= self.len)),
            slice: PhantomData,
        }
    }

    #[inline]
    fn common_prefix(self, other: Self) -> Self {
        let index = r#unsized::common_prefix(self.as_slice(), other.as_slice());

        Self {
            ptr: self.ptr,
            len: index,
            terminate: T::new(
                self.terminate.get()
                    && other.terminate.get()
                    && index == self.len
                    && index == other.len,
            ),
            slice: PhantomData,
        }
    }
}

#[doc(hidden)]
#[repr(transparent)]
#[derive(Debug, Default)]
pub struct Writer(Vec<u8>);

impl Writer {
    unsafe fn as_slice_unchecked<I: r#unsized::Invariant, R: ?Sized>(&self) -> &Slice<I, R> {
        let raw = I::Terminate::trim(self.0.as_slice());
        unsafe { Slice::<I, R>::new_unchecked(core::mem::transmute_copy::<&[u8], &R>(&raw)) }
    }
}

impl<'k, T: Terminate> key::Write<Reader<'k, T>> for Writer {
    type Len = Byte;

    #[inline]
    fn new(prefix: Reader<'k, T>, key: edge::Le) -> (Self, Self::Len) {
        let len = prefix.len() + key.len().into();
        let mut buffer = Vec::new();
        buffer.extend_from_slice(prefix.as_slice());
        if prefix.terminate.get() {
            buffer.push(u8::MIN);
            validate_eq!(key.len().bits(), 0);
        } else {
            buffer.extend(key);
        }
        (Writer(buffer), len)
    }

    #[inline]
    fn replace(&mut self, start: Self::Len, node: u8, edge: edge::Le) -> Self::Len {
        validate!(start <= Byte::new(self.0.len()));
        self.0.truncate(start.bytes());
        self.0.push(node);
        self.0.extend(edge);
        Byte::new(self.0.len())
    }
}

#[cfg(feature = "proptest")]
pub(crate) mod proptest {
    use proptest::arbitrary::Arbitrary;
    use proptest::collection::SizeRange;
    use proptest::collection::vec;
    use proptest::prelude::Strategy;
    use proptest::prop_oneof;
    use proptest::strategy::BoxedStrategy;
    use proptest::test_runner::TestRng;
    use rand::distr::Distribution;
    use rand::distr::SampleString;
    use rand::distr::StandardUniform;
    use rand::distr::Uniform;

    use crate::key::BoxedSlice;
    use crate::key::NonNull;
    use crate::key::Terminated;

    impl Arbitrary for BoxedSlice<NonNull, [u8]> {
        type Parameters = SizeRange;
        type Strategy = BoxedStrategy<Self>;

        fn arbitrary_with(len: Self::Parameters) -> Self::Strategy {
            perturb::<0, false>(vec(1..=u8::MAX, len.clone()), len)
                .prop_map(Vec::into_boxed_slice)
                .prop_map(|boxed_slice| unsafe { Self::new_unchecked(boxed_slice) })
                .boxed()
        }
    }

    impl<const TERMINATOR: u8> Arbitrary for BoxedSlice<Terminated<TERMINATOR>, [u8]> {
        type Parameters = SizeRange;
        type Strategy = BoxedStrategy<Self>;

        fn arbitrary_with(len: Self::Parameters) -> Self::Strategy {
            let len = len.start()..=len.end_incl().checked_sub(1).expect("Length must be > 1");
            perturb::<TERMINATOR, false>(
                vec(
                    if TERMINATOR > u8::MIN && TERMINATOR < u8::MAX {
                        prop_oneof![
                            (TERMINATOR - 1) as u32 => u8::MIN..=TERMINATOR - 1,
                            (u8::MAX - TERMINATOR - 1) as u32 => TERMINATOR + 1..=u8::MAX,
                        ]
                        .boxed()
                    } else {
                        let lower = (TERMINATOR == u8::MIN) as u8;
                        let upper = (TERMINATOR == u8::MAX) as u8;
                        (lower..=u8::MAX - upper).boxed()
                    },
                    len.clone(),
                ),
                len.into(),
            )
            .prop_map(|mut vec| {
                vec.push(TERMINATOR);
                vec
            })
            .prop_map(Vec::into_boxed_slice)
            .prop_map(|boxed_slice| unsafe { Self::new_unchecked(boxed_slice) })
            .boxed()
        }
    }

    // 0x21
    const ASCII_LOWER: u8 = b'!';
    // 0x7E
    const ASCII_UPPER: u8 = b'~';

    impl Arbitrary for BoxedSlice<NonNull, str> {
        type Parameters = SizeRange;
        type Strategy = BoxedStrategy<Self>;

        fn arbitrary_with(len: Self::Parameters) -> Self::Strategy {
            perturb::<0, true>(vec(ASCII_LOWER..=ASCII_UPPER, len.clone()), len)
                .prop_map(|vec| String::from_utf8(vec).unwrap())
                .prop_map(String::into_boxed_str)
                .prop_map(|boxed_str| unsafe { Self::new_unchecked(boxed_str) })
                .boxed()
        }
    }

    impl<const TERMINATOR: u8> Arbitrary for BoxedSlice<Terminated<TERMINATOR>, str> {
        type Parameters = SizeRange;
        type Strategy = BoxedStrategy<Self>;

        fn arbitrary_with(len: Self::Parameters) -> Self::Strategy {
            assert!(
                TERMINATOR >= ASCII_LOWER && TERMINATOR <= ASCII_UPPER,
                "Terminator {TERMINATOR:#x} must be in ASCII printable range {ASCII_LOWER:#x}-{ASCII_UPPER:#x}"
            );

            let len = len.start()..=len.end_incl().checked_sub(1).expect("Length must be > 1");

            perturb::<TERMINATOR, true>(
                vec(
                    if TERMINATOR > ASCII_LOWER && TERMINATOR < ASCII_UPPER {
                        prop_oneof![
                            (TERMINATOR - ASCII_LOWER - 1) as u32 => ASCII_LOWER..=TERMINATOR - 1,
                            (ASCII_UPPER - TERMINATOR - 1) as u32 => TERMINATOR + 1..=ASCII_UPPER,
                        ]
                        .boxed()
                    } else {
                        let lower = (TERMINATOR == ASCII_LOWER) as u8;
                        let upper = (TERMINATOR == ASCII_UPPER) as u8;
                        (ASCII_LOWER + lower..=ASCII_UPPER - upper).boxed()
                    },
                    len.clone(),
                ),
                len.into(),
            )
            .prop_map(|mut vec| {
                vec.push(TERMINATOR);
                vec
            })
            .prop_map(|vec| String::from_utf8(vec).unwrap())
            .prop_map(String::into_boxed_str)
            .prop_map(|boxed_str| unsafe { Self::new_unchecked(boxed_str) })
            .boxed()
        }
    }

    fn perturb<const RESERVE: u8, const STR: bool>(
        vec: impl Strategy<Value = Vec<u8>>,
        len: SizeRange,
    ) -> impl Strategy<Value = Vec<u8>> {
        use proptest::prelude::Rng as _;

        let random = |mut rng: TestRng| loop {
            match if STR {
                rng.random_range(ASCII_LOWER..=ASCII_UPPER)
            } else {
                rng.random()
            } {
                byte if byte == RESERVE => continue,
                byte => break byte,
            }
        };

        vec.prop_perturb(move |mut vec, mut rng| {
            match rng.random_range(0..4) {
                1 if vec.len() < len.end_incl() => vec.push(random(rng)),
                2 if vec.len() > len.start() => drop(vec.pop()),
                3 if let Some(last) = vec.last_mut()
                    && (!STR || last.is_ascii()) =>
                {
                    *last = random(rng)
                }
                _ => (),
            }
            vec
        })
    }

    impl Distribution<BoxedSlice<NonNull, str>> for StandardUniform {
        fn sample<R: rand::Rng + ?Sized>(&self, rng: &mut R) -> BoxedSlice<NonNull, str> {
            let uniform = Uniform::new_inclusive(1 as char, char::MAX).unwrap();
            let string = SampleString::sample_string(&uniform, rng, 32);
            unsafe { BoxedSlice::new_unchecked(string.into_boxed_str()) }
        }
    }
}

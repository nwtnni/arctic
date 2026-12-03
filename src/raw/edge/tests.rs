#[cfg(feature = "proptest")]
mod sequential {
    use core::fmt::Debug;

    use crate::raw::Edge;
    use crate::raw::edge::Meta;
    use crate::raw::key::Len;

    /// An expansion followed by a compression results in the same edge.
    pub(crate) fn expand_compress_inverse<M>(meta: M)
    where
        M: Meta<Len: Debug>,
    {
        for index in meta.len().range_inclusive() {
            let Some((parent, byte, child)) = meta.try_expand(index) else {
                assert_eq!(index, meta.len());
                continue;
            };

            let actual = parent.try_compress(byte, child).unwrap();
            assert!(
                actual == meta
                    // NOTE: `Eq` implementation ignores flags for scan
                    // purposes, so we check them manually here.
                    && actual.is_frozen() == meta.is_frozen()
                    && actual.is_value() == meta.is_value(),
                "Expand compress mismatch:\n\
                    {meta:x?}@{index:x?}\n\
                    {parent:x?} - {byte:x?} - {child:x?}\n\
                    {actual:x?}",
            );
        }
    }

    /// An expansion (a) preserves total key bytes, and (b) preserves flags in the child edge.
    pub(crate) fn expand_correct<M>(meta: M)
    where
        M: Meta<Len: Debug>,
    {
        for index in meta.len().range_inclusive() {
            let Some((parent, byte, child)) = meta.try_expand(index) else {
                assert_eq!(index, meta.len());
                continue;
            };

            assert_eq!(
                meta.len(),
                parent.len() + <M as Meta>::Len::BYTE + child.len(),
                "Expand length mismatch:\n\
                    {meta:x?}@{index:x?}\n\
                    {parent:x?} - {byte:x?} - {child:x?}",
            );

            assert!(
                meta.is_frozen() == child.is_frozen() && meta.is_value() == child.is_value(),
                "Expand child mismatch:\n\
                    {meta:x?}@{index:x?}\n\
                    {parent:x?} - {byte:x?} - {child:x?}",
            );

            assert!(
                !parent.is_frozen() && !parent.is_value(),
                "Expand parent mismatch:\n\
                    {meta:x?}@{index:x?}\n\
                    {parent:x?} - {byte:x?} - {child:x?}",
            );
        }
    }

    /// `M::eq` is reflexive.
    #[expect(clippy::eq_op)]
    pub(crate) fn eq_reflexive<M>(meta: M)
    where
        M: Meta,
    {
        assert_eq!(meta, meta)
    }

    /// `M::cmp` returns equal if and only if `M::eq`.
    pub(crate) fn eq_ord_consistent<M>(left: M, right: M)
    where
        M: Meta,
    {
        assert_eq!(left.cmp(&right).is_eq(), left == right)
    }

    /// `left < right` if and only if `right > left`.
    pub(crate) fn ord_antisymmetric<M>(left: M, right: M)
    where
        M: Meta,
    {
        assert_eq!(left.cmp(&right), right.cmp(&left).reverse())
    }

    /// `M::cmp` ignores freeze and value flag bits.
    pub(crate) fn ord_ignores_flags<M>(left: M, right: M)
    where
        M: Meta,
    {
        assert_eq!(
            left.cmp(&right),
            left.with_value(!left.is_value()).cmp(&right)
        );

        assert_eq!(
            left.cmp(&right),
            left.with_frozen(!left.is_frozen()).cmp(&right)
        );

        assert_eq!(
            left.cmp(&right),
            left.with_value(!left.is_value())
                .with_frozen(!left.is_frozen())
                .cmp(&right)
        );
    }

    /// `Edge::new_value` creates an edge with the value bit set.
    pub(crate) fn new_value_is_value<M>(meta: M, value: u64)
    where
        M: Meta,
    {
        assert!(Edge::<M>::new_value(meta, value).meta().is_value())
    }

    /// `M::into_iter` returns an iterator of `M::len` bytes.
    pub(crate) fn into_iter_len_consistent<M>(meta: M)
    where
        M: Meta,
    {
        let len = meta.len().bytes();
        assert_eq!(meta.into_iter().count(), len);
    }

    macro_rules! impl_suite {
        ($module:ident, $type:ty) => {
            mod $module {
                proptest::proptest! {
                    #![proptest_config(proptest::test_runner::Config::with_cases(100_000))]

                    #[test]
                    fn expand_compress_inverse(meta: $type) {
                        super::expand_compress_inverse::<$type>(meta)
                    }

                    #[test]
                    fn expand_correct(meta: $type) {
                        super::expand_correct::<$type>(meta)
                    }

                    #[test]
                    fn eq_reflexive(meta: $type) {
                        super::eq_reflexive::<$type>(meta)
                    }

                    #[test]
                    fn eq_ord_consistent(left: $type, right: $type) {
                        super::eq_ord_consistent::<$type>(left, right)
                    }

                    #[test]
                    fn ord_antisymmetric(left: $type, right: $type) {
                        super::ord_antisymmetric::<$type>(left, right)
                    }

                    #[test]
                    fn ord_ignores_flags(left: $type, right: $type) {
                        super::ord_ignores_flags::<$type>(left, right)
                    }

                    #[test]
                    fn new_value_is_value(meta: $type, value: u64) {
                        super::new_value_is_value::<$type>(meta, value)
                    }

                    #[test]
                    fn into_iter_len_consistent(meta: $type) {
                        super::into_iter_len_consistent::<$type>(meta)
                    }
                }
            }
        };
    }

    impl_suite!(le, crate::raw::edge::Le);
    impl_suite!(be_32, crate::raw::edge::Be<32>);
    impl_suite!(be_56, crate::raw::edge::Be<56>);
    impl_suite!(slice_bool, crate::raw::edge::Slice<bool>);
    impl_suite!(slice_unit, crate::raw::edge::Slice<()>);
}

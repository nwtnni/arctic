#[cfg(feature = "proptest")]
mod sequential {
    use crate::key::Len as _;
    use crate::key::Read;
    use crate::raw::edge;

    // Common prefix is consistent with len, prefix, and suffix
    fn common_prefix<R: Read>(left: R, right: R) {
        let prefix = left.common_prefix(right);

        assert!(prefix.len() <= left.len());
        assert!(prefix.len() <= right.len());

        assert_eq!(prefix, left.prefix(prefix.len()));
        assert_eq!(prefix, right.prefix(prefix.len()));

        if let Some((left, right)) = Option::zip(
            left.suffix(prefix.len())
                .get_byte(<R::Edge as edge::Meta>::Len::ZERO),
            right
                .suffix(prefix.len())
                .get_byte(<R::Edge as edge::Meta>::Len::ZERO),
        ) {
            assert_ne!(left, right);
        }
    }

    /// `match_exact` (if overridden) is consistent with `match_prefix`
    /// for arbitrary key-edge pairs.
    fn match_exact_match_prefix<R: Read>(reader: R, edge: R::Edge) {
        use crate::raw::edge::Meta as _;

        let exact = reader.match_exact(edge);
        let prefix = reader.match_prefix(edge);

        assert!(exact.is_none_or(|exact| prefix >= exact));

        if prefix >= edge.len() {
            assert_eq!(exact, Some(edge.len()));
        } else {
            assert!(exact.is_none());
        }
    }

    /// `get_edge` returns an edge that is an exact match.
    fn get_edge_match<R: Read>(reader: R) {
        let max = <R::Edge as edge::Meta>::Len::MAX;

        reader
            .len()
            .range_inclusive()
            .map(|len| reader.prefix(len))
            .for_each(|reader| {
                let edge = reader.get_edge(max);
                let exact = reader.match_exact(edge).unwrap();
                let prefix = reader.match_prefix(edge);

                if reader.len() >= max.into() {
                    assert_eq!(exact, max);
                    assert_eq!(prefix, max);
                } else {
                    assert_eq!(reader.len(), exact.into());
                    assert!(prefix >= exact);
                }
            })
    }

    /// Iterating with `get_edge` and `suffix` covers the entire key.
    fn get_edge_loop<R: Read>(mut reader: R) {
        use crate::raw::edge::Meta as _;

        let total = reader.len();
        let mut partial = R::Len::ZERO;

        while reader.len() > R::Len::ZERO {
            let edge = reader.get_edge(<R::Edge as edge::Meta>::Len::MAX);
            partial += edge.len().into();
            reader = reader.suffix(edge.len().into());
        }

        assert_eq!(total, partial);
    }

    macro_rules! impl_suite {
        ($module:ident, $key:ty) => {
            impl_suite!($module, $key, $key);
        };

        ($module:ident, $key:ty, $convert:ty) => {
            mod $module {
                use core::borrow::Borrow as _;

                use crate::key::Key;

                proptest::proptest! {
                    #![proptest_config(proptest::test_runner::Config::with_cases(100_000))]

                    #[test]
                    fn common_prefix_random(left: $key, right: $key) {
                        let left: &<$key as Key>::Borrowed = left.borrow();
                        let left = <$convert as Key>::Read::from(left);

                        let right: &<$key as Key>::Borrowed = right.borrow();
                        let right = <$convert as Key>::Read::from(right);

                        super::common_prefix(left, right);
                    }

                    #[test]
                    fn common_prefix_prefix(key: $key) {
                        use crate::key::Len as _;
                        use crate::key::Read as _;

                        let key: &<$key as Key>::Borrowed = key.borrow();
                        let key = <$convert as Key>::Read::from(key);
                        for len in key.len().range_inclusive() {
                            super::common_prefix(key, key.prefix(len));
                        }
                    }

                    #[test]
                    fn match_exact_match_prefix(key: $key, edge: <$convert as Key>::Edge) {
                        let key: &<$key as Key>::Borrowed = key.borrow();
                        let key = <$convert as Key>::Read::from(key);
                        super::match_exact_match_prefix(key, edge)
                    }

                    #[test]
                    fn get_edge_match(key: $key) {
                        let key: &<$key as Key>::Borrowed = key.borrow();
                        let key = <$convert as Key>::Read::from(key);
                        super::get_edge_match(key)
                    }

                    #[test]
                    fn get_edge_loop(key: $key) {
                        let key: &<$key as Key>::Borrowed = key.borrow();
                        let key = <$convert as Key>::Read::from(key);
                        super::get_edge_loop(key)
                    }
                }
            }
        };
    }

    impl_suite!(u16, u16);
    impl_suite!(u32, u32);
    impl_suite!(u64, u64);
    impl_suite!(u128, u128);
    impl_suite!(array_27, [u8; 27]);

    impl_suite!(
        boxed_slice_non_null,
        crate::key::BoxedSlice<crate::key::NonNull>
    );
    impl_suite!(
        boxed_slice_terminated_1,
        crate::key::BoxedSlice<crate::key::Terminated<1>>
    );
    impl_suite!(
        boxed_str_non_null,
        crate::key::BoxedStr<crate::key::NonNull>
    );
    impl_suite!(
        boxed_str_terminated_excl,
        crate::key::BoxedStr<crate::key::Terminated<b'!'>>
    );

    impl_suite!(
        slice_non_null,
        crate::key::BoxedSlice<crate::key::NonNull>,
        &crate::key::Slice<crate::key::NonNull>
    );
    impl_suite!(
        slice_terminated_0,
        crate::key::BoxedSlice<crate::key::Terminated<0>>,
        &crate::key::Slice<crate::key::Terminated<0>>
    );
    impl_suite!(
        str_non_null,
        crate::key::BoxedStr<crate::key::NonNull>,
        &crate::key::Str<crate::key::NonNull>
    );
    impl_suite!(
        str_terminated_tilde,
        crate::key::BoxedStr<crate::key::Terminated<b'~'>>,
        &crate::key::Str<crate::key::Terminated<b'~'>>
    );
}

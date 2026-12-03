#[cfg(feature = "proptest")]
mod sequential {
    use crate::Key;
    use crate::key::Len as _;
    use crate::key::Read;
    use crate::raw::edge;

    // Common prefix is consistent with len, prefix, and suffix
    fn common_prefix<'k, K: Key>(left: impl Into<K::Read<'k>>, right: impl Into<K::Read<'k>>) {
        let left = left.into();
        let right = right.into();
        let prefix = left.common_prefix(right);

        assert!(prefix.len() <= left.len());
        assert!(prefix.len() <= right.len());

        assert_eq!(prefix, left.prefix(prefix.len()));
        assert_eq!(prefix, right.prefix(prefix.len()));

        if let Some((left, right)) = Option::zip(
            left.suffix(prefix.len())
                .get_byte(<K::Edge as edge::Meta>::Len::ZERO),
            right
                .suffix(prefix.len())
                .get_byte(<K::Edge as edge::Meta>::Len::ZERO),
        ) {
            assert_ne!(left, right);
        }
    }

    /// `match_exact` (if overridden) is consistent with `match_prefix`
    /// for arbitrary key-edge pairs.
    fn match_exact_match_prefix<K: Key>(key: K, edge: K::Edge) {
        use crate::raw::edge::Meta as _;

        let reader = K::Read::from(key.borrow());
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
    fn get_edge_match<K: Key>(key: K) {
        let reader = K::Read::from(key.borrow());
        let max = <K::Edge as edge::Meta>::Len::MAX;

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
    fn get_edge_loop<K: Key>(key: K) {
        use crate::raw::edge::Meta as _;

        let mut reader = K::Read::from(key.borrow());
        let total = reader.len();
        let mut partial = K::Len::ZERO;

        while reader.len() > K::Len::ZERO {
            let edge = reader.get_edge(<K::Edge as edge::Meta>::Len::MAX);
            partial += edge.len().into();
            reader = reader.suffix(edge.len().into());
        }

        assert_eq!(total, partial);
    }

    macro_rules! impl_suite {
        ($module:ident, $key:ty) => {
            mod $module {
                use core::borrow::Borrow as _;

                use crate::key::Key;

                proptest::proptest! {
                    #![proptest_config(proptest::test_runner::Config::with_cases(100_000))]

                    #[test]
                    fn common_prefix_random(left: $key, right: $key) {
                        let left: &<$key as Key>::Borrowed = left.borrow();
                        let right: &<$key as Key>::Borrowed = right.borrow();
                        super::common_prefix::<$key>(left, right);
                    }

                    #[test]
                    fn common_prefix_prefix(key: $key) {
                        use crate::key::Len as _;
                        use crate::key::Read as _;

                        let key: &<$key as Key>::Borrowed = key.borrow();
                        let key = <$key as Key>::Read::from(key);
                        for len in key.len().range_inclusive() {
                            super::common_prefix::<$key>(key,  key.prefix(len));
                        }
                    }

                    #[test]
                    fn match_exact_match_prefix(key: $key, edge: <$key as Key>::Edge) {
                        super::match_exact_match_prefix(key, edge)
                    }

                    #[test]
                    fn get_edge_match(key: $key) {
                        super::get_edge_match(key)
                    }

                    #[test]
                    fn get_edge_loop(key: $key) {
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
        boxed_str_terminated_newline,
        crate::key::BoxedStr<crate::key::Terminated<b'!'>>
    );
}

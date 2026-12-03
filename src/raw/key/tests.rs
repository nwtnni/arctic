#[cfg(feature = "proptest")]
mod sequential {
    use crate::Key;
    use crate::key::Len as _;
    use crate::key::Read;
    use crate::raw::edge;

    // Common prefix is consistent with len, prefix, and suffix
    fn common_prefix<'k, K>(left: impl Into<K::Read<'k>>, right: impl Into<K::Read<'k>>)
    where
        K: Key,
    {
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

    macro_rules! impl_suite {
        ($module:ident, $key:ty) => {
            mod $module {
                use core::borrow::Borrow as _;

                use crate::key::Key;

                proptest::proptest! {
                    #![proptest_config(proptest::test_runner::Config::with_cases(1_000_000))]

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

use crate::raw::node::KeyIndex;
use crate::raw::node::header::Header;
use crate::raw::set::Set256;

/// A successful `get` means `get_or_insert` returns the same index
pub(crate) fn get_implies_get_or_insert<H: Header>(header: H) {
    for key in u8::MIN..=u8::MAX {
        if let Some(index) = header.get(key) {
            assert_eq!(header.get_or_insert(key), Some(index));
        }
    }
}

/// A successful `get_or_insert` means `get` returns the same index
pub(crate) fn get_or_insert_implies_get<H: Header>(header: H) {
    for key in u8::MIN..=u8::MAX {
        if let Some(index) = header.get_or_insert(key) {
            assert_eq!(header.get(key), Some(index), "mismatch on key {key:#x}");
        }
    }
}

/// Consecutive `get_or_insert` calls return the same index
pub(crate) fn get_or_insert_idempotent<H: Header>(header: H, key: u8) {
    let index = header.get_or_insert(key);
    for _ in 0..5 {
        assert_eq!(header.get_or_insert(key), index);
    }
}

/// Every entry returned from `keys`:
/// 1. Is consistent with `get` and `get_or_insert`
/// 2. Has a unique key byte and index
pub(crate) fn keys_get_consistent<H: Header>(header: H, lower: u8, upper: u8) {
    let mut key_set = Set256::default();
    let mut index_set = Set256::default();

    let mut keys = H::KeyIter::default();
    header.keys(Some(lower), Some(upper), &mut keys);

    for KeyIndex { key, index } in keys {
        assert_eq!(header.get(key), Some(index), "mismatch on key {key:#x}");
        assert_eq!(header.get_or_insert(key), Some(index));

        assert!((lower..=upper).contains(&key));
        assert!(key_set.insert_mut(key));
        assert!(index_set.insert_mut(index));
    }
}

/// Freezing prevents insertion
pub(crate) fn freeze_no_insert<H: Header>(header: H) {
    header.freeze();

    for key in 0..=u8::MAX {
        match header.get(key) {
            None => assert!(header.get_or_insert(key).is_none()),
            Some(index) => assert_eq!(header.get_or_insert(key), Some(index)),
        }
    }
}

macro_rules! impl_suite {
    ($module:ident, $strategy:expr) => {
        mod $module {
            #[allow(unused)]
            use proptest::strategy::Strategy as _;

            use crate::raw::node::iter::bound;

            proptest::proptest! {
                #![proptest_config(proptest::test_runner::Config::with_cases(100_000))]

                #[test]
                fn get_implies_get_or_insert(header in $strategy) {
                    super::get_implies_get_or_insert(header)
                }

                #[test]
                fn get_or_insert_implies_get(header in $strategy) {
                    super::get_or_insert_implies_get(header)
                }

                #[test]
                fn get_or_insert_idempotent(header in $strategy, key: u8) {
                    super::get_or_insert_idempotent(header, key)
                }

                #[test]
                fn keys_get_consistent(header in $strategy, (lower, upper) in bound()) {
                    super::keys_get_consistent(header, lower, upper)
                }

                #[test]
                fn freeze_no_insert(header in $strategy) {
                    super::freeze_no_insert(header)
                }
            }
        }
    };
}

impl_suite!(
    node_3,
    proptest::arbitrary::any_with::<crate::raw::node::node_3::Header>((0, 3))
        .prop_map(crate::sync::Atomic64::new)
);
impl_suite!(
    node_15,
    proptest::arbitrary::any_with::<crate::raw::node::node_15::Header>((0, 15))
        .prop_map(crate::sync::Atomic128::new)
);
impl_suite!(
    node_47,
    proptest::arbitrary::any_with::<crate::raw::node::node_47::Header>((1, 47))
);
impl_suite!(
    node_60,
    proptest::arbitrary::any_with::<crate::raw::node::node_60::Header>((0, 60))
);

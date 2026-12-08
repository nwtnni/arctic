use crate::raw::set::Set256;

/// Concurrent calls to `get_or_insert` for the same key are idempotent.
pub(crate) fn get_or_insert_same_idempotent<H>(header: H, key: u8)
where
    H: crate::raw::node::header::Header,
{
    crate::sync::check_dfs(None, move || {
        let header = header.clone();
        crate::sync::thread::scope(|scope| {
            let index_a = scope.spawn(|| header.get_or_insert(key));
            let index_b = header.get_or_insert(key);
            let index_a = index_a.join().unwrap();
            assert_eq!(index_a, index_b);
        });
    })
}

/// Concurrent calls to `get_or_insert` for different keys are consistent.
pub(crate) fn get_or_insert_different_consistent<H>(header: H, key_a: u8, key_b: u8)
where
    H: crate::raw::node::header::Header,
{
    assert_ne!(key_a, key_b);

    crate::sync::check_dfs(None, move || {
        let expect_a = header.get(key_a);
        let expect_b = header.get(key_b);
        let len = header.len();

        let header = header.clone();
        crate::sync::thread::scope(|scope| {
            let index_a = scope.spawn(|| header.get_or_insert(key_a));
            let index_b = header.get_or_insert(key_b);
            let index_a = index_a.join().unwrap();
            match ((expect_a, index_a), (expect_b, index_b)) {
                // Impossible
                ((Some(_), None), _) | (_, (Some(_), None)) => {
                    unreachable!("get_or_insert must return existing mapping")
                }
                // Two insertions
                ((None, Some(index_a)), (None, Some(index_b))) => {
                    assert!(
                        index_a as usize == len && index_b as usize == len + 1
                            || index_a as usize == len + 1 && index_b as usize == len,
                        "Inconsistent insertions: {header:#x?}"
                    );
                }
                // Zero insertions because both keys are present
                ((Some(expect_a), Some(index_a)), (Some(expect_b), Some(index_b))) => {
                    assert_eq!(expect_a, index_a);
                    assert_eq!(expect_b, index_b);
                }
                // One insertion, other may fail (None, None) or find key (Some, Some)
                ((None, Some(inserted)), (expect, index))
                | ((expect, index), (None, Some(inserted))) => {
                    assert_eq!(inserted as usize, len);
                    assert_eq!(expect, index);
                    if expect.is_none() {
                        assert!(header.is_frozen() || len + 1 == H::TYPE.capacity());
                    }
                }
                // Zero insertions because of at last one failure to insert
                ((expect_a, index_a), (expect_b, index_b)) => {
                    assert_eq!(expect_a, index_a);
                    assert_eq!(expect_b, index_b);
                    assert!(header.is_frozen() || len == H::TYPE.capacity());
                }
            }
        });
    })
}

/// If concurrent calls to `get` and `get_or_insert` conflict:
/// - If the key was present, then it is observed by both
/// - Otherwise, `get` linearizes before or after the `get_or_insert`
pub(crate) fn get_get_or_insert_same_consistent<H>(header: H, key: u8)
where
    H: crate::raw::node::header::Header,
{
    crate::sync::check_dfs(None, move || {
        let expect = header.get(key);
        let len = header.len();

        let header = header.clone();
        crate::sync::thread::scope(|scope| {
            let get = scope.spawn(|| header.get(key));
            let get_or_insert = header.get_or_insert(key);
            let get = get.join().unwrap();

            match expect {
                // Key was present in header
                Some(expect) => {
                    assert_eq!(get, Some(expect));
                    assert_eq!(get_or_insert, Some(expect));
                }
                None => match (get, get_or_insert) {
                    // `get` linearized before `get_or_insert`
                    // `get_or_insert` appended a mapping
                    (None, Some(get_or_insert)) => {
                        assert_eq!(get_or_insert as usize, len);
                    }
                    // `get` linearized after `get_or_insert`
                    (Some(get), Some(get_or_insert)) => {
                        assert_eq!(get, get_or_insert);
                    }
                    // Header is frozen, or cannot hold more mappings
                    (None, None) => {
                        assert!(header.is_frozen() || len == H::TYPE.capacity());
                    }
                    (Some(get), None) => {
                        unreachable!("Get observed non-existent index {get:?}")
                    }
                },
            }
        });
    })
}

/// If a call to `get_or_insert` overlaps with `keys`:
/// - If the key was present, then it is observed by both
/// - Otherwise, `get_or_insert` linearizes before or after `keys`
pub(crate) fn get_or_insert_keys_consistent<H>(header: H, key: u8)
where
    H: crate::raw::node::header::Header,
{
    crate::sync::check_pct(1_000, 8, move || {
        let expect = header.get(key);
        let len = header.len();
        let mut iter = H::KeyIter::default();
        header.keys(None, None, &mut iter);

        let expected_key_set = iter.map(|entry| entry.key).collect::<Set256>();
        assert_eq!(expected_key_set.len(), len);

        let header = header.clone();
        crate::sync::thread::scope(|scope| {
            let get_or_insert = scope.spawn(|| header.get_or_insert(key));
            let mut iter = H::KeyIter::default();
            header.keys(None, None, &mut iter);
            let get_or_insert = get_or_insert.join().unwrap();

            let mut actual_key_set = Set256::default();
            let mut actual_index = None;
            for entry in iter {
                assert!(actual_key_set.insert_mut(entry.key));
                if entry.key == key {
                    actual_index = Some(entry.index);
                }
            }

            match (expect, get_or_insert) {
                (Some(expect), Some(get_or_insert)) => {
                    assert_eq!(get_or_insert, expect);
                    assert_eq!(actual_key_set.len(), len);
                }
                (None, None) => {
                    assert!(header.is_frozen() || len == H::TYPE.capacity());
                    assert_eq!(actual_key_set.len(), len);
                }
                (Some(_), None) => {
                    unreachable!("get_or_insert must return existing mapping")
                }
                (None, Some(index)) => {
                    assert_eq!(index as usize, len);
                    if let Some(actual) = actual_index {
                        assert_eq!(actual, index);
                        actual_key_set.remove_mut(key);
                    }
                    assert_eq!(actual_key_set, expected_key_set);
                }
            }
        })
    })
}

/// Any number of overlapping calls to `get_or_insert` are consistent.
pub(crate) fn get_or_insert_many_consistent<H>(header: H, keys: Vec<u8>)
where
    H: crate::raw::node::header::Header,
{
    crate::sync::check_pct(1_000, 8, move || {
        let header = &header.clone();

        crate::sync::thread::scope(|scope| {
            let mut outcomes = [None; 256];
            keys.iter()
                .copied()
                .map(|key| scope.spawn(move || (key, header.get_or_insert(key))))
                .collect::<Vec<_>>()
                .into_iter()
                .map(|handle| handle.join())
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
                .into_iter()
                .for_each(|(key, index)| match outcomes[key as usize] {
                    Some(old) => assert_eq!(index, old),
                    None => outcomes[key as usize] = Some(index),
                });

            let mut iter = H::KeyIter::default();
            header.keys(None, None, &mut iter);

            let key_set = iter.map(|entry| entry.key).collect::<Set256>();
            assert_eq!(key_set.len(), header.len());
        });
    })
}

macro_rules! impl_suite {
    ($module:ident, $strategy:expr) => {
        mod $module {
            use proptest::collection::vec;
            #[allow(unused)]
            use proptest::strategy::Strategy as _;

            proptest::proptest! {
                #![proptest_config(proptest::test_runner::Config::with_cases(1_000))]

                #[test]
                fn get_or_insert_same_idempotent(header in $strategy, key: u8) {
                    super::get_or_insert_same_idempotent(header, key)
                }

                #[test]
                fn get_or_insert_different_consistent(header in $strategy, key_a: u8, key_b: u8) {
                    proptest::prop_assume!(key_a != key_b, "Keys must be different");
                    super::get_or_insert_different_consistent(header, key_a, key_b)
                }

                #[test]
                fn get_get_or_insert_same_consistent(header in $strategy, key: u8) {
                    super::get_get_or_insert_same_consistent(header, key)
                }

                #[test]
                fn get_or_insert_keys_consistent(header in $strategy, key: u8) {
                    super::get_or_insert_keys_consistent(header, key)
                }

                #[test]
                fn get_or_insert_many_consistent(header in $strategy, keys in vec(u8::MIN..=u8::MAX, 2..8)) {
                    super::get_or_insert_many_consistent(header, keys)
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

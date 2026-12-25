#![cfg(feature = "smr-hazard")]

use arctic::concurrent::smr::Hazard;
use arctic::{ConcurrentMap, Order};

#[test]
fn hazard_all_does_not_panic() {
    let map = ConcurrentMap::<u64, u64, Hazard<u64, u64>>::default();
    map.insert(1, 2).expect("Key not present");
    map.insert(3, 4).expect("Key not present");

    assert_eq!(map.range(1..=3).entries(Order::Ascend).count(), 2);
    assert_eq!(map.all().entries(Order::Ascend).count(), 2);
}

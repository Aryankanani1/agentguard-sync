//! Seeded record choice: both targets (`http`, `pg`) pick one record per increment the same way,
//! so their contention is comparable (DESIGN.md §16.5).

/// A worker's stream of record indexes in `0..records` (splitmix64), seeded by `(seed, worker)`.
pub struct Picker {
    state: u64,
}

impl Picker {
    pub fn new(seed: u64, worker: usize) -> Self {
        Self {
            state: seed
                .wrapping_mul(0x9e37_79b9_7f4a_7c15)
                .wrapping_add(worker as u64),
        }
    }

    pub fn next(&mut self, records: usize) -> usize {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        (z % records as u64) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::Picker;

    fn draws(seed: u64, worker: usize, records: usize, n: usize) -> Vec<usize> {
        let mut p = Picker::new(seed, worker);
        (0..n).map(|_| p.next(records)).collect()
    }

    #[test]
    fn same_seed_and_worker_give_the_same_records() {
        assert_eq!(draws(1, 3, 64, 100), draws(1, 3, 64, 100));
        assert_ne!(draws(1, 3, 64, 100), draws(1, 4, 64, 100));
        assert_ne!(draws(1, 3, 64, 100), draws(2, 3, 64, 100));
    }

    #[test]
    fn covers_every_record_and_one_record_is_always_zero() {
        let seen: std::collections::BTreeSet<usize> = draws(1, 0, 64, 5_000).into_iter().collect();
        assert_eq!(seen, (0..64).collect());
        assert!(draws(1, 0, 1, 100).iter().all(|&r| r == 0));
    }
}

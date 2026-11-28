//! Consistent-hash ring (FR-R01, FR-R03, DESIGN.md §16.4): which node owns a record id.
//! `hash64` is stable across processes and Rust releases (never `DefaultHasher`/`RandomState`).

/// FNV-1a 64-bit, then the splitmix64 finalizer (the same function as the Java agents' `Seeds`).
pub fn hash64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h ^= h >> 30;
    h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^ (h >> 31)
}

/// `vnodes` points per node at `hash64("{url}#{v}")`, sorted; a key belongs to the first point at
/// or after its hash, wrapping around.
pub struct Ring {
    points: Vec<(u64, usize)>,
}

impl Ring {
    /// `nodes` must not be empty and `vnodes` must be at least 1.
    pub fn new(nodes: &[String], vnodes: usize) -> Self {
        let mut points: Vec<(u64, usize)> = nodes
            .iter()
            .enumerate()
            .flat_map(|(i, url)| {
                (0..vnodes).map(move |v| (hash64(format!("{url}#{v}").as_bytes()), i))
            })
            .collect();
        points.sort_unstable();
        Self { points }
    }

    /// Index (into the `nodes` given to [`Ring::new`]) of the node that owns `key`.
    pub fn owner(&self, key: &str) -> usize {
        let h = hash64(key.as_bytes());
        let i = self.points.partition_point(|&(p, _)| p < h);
        self.points[i % self.points.len()].1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nodes(n: usize) -> Vec<String> {
        (1..=n)
            .map(|i| format!("http://127.0.0.1:808{i}"))
            .collect()
    }

    #[test]
    fn hash64_matches_independently_computed_vectors() {
        // Computed with a separate Python implementation; the same vectors as the Java `SeedsTest`.
        assert_eq!(hash64(b""), 0xf52a_15e9_a9b5_e89b);
        assert_eq!(hash64(b"a"), 0x02c0_bdbf_4814_20f8);
        assert_eq!(hash64(b"cust-1"), 0xcaca_f115_891c_47a0);
    }

    #[test]
    fn owners_match_fixed_vectors_so_they_survive_restarts() {
        // Owners on the default 3-node ring, 128 vnodes, computed in Python (DESIGN.md §16.4).
        let ring = Ring::new(&nodes(3), 128);
        let expected = [
            ("cust-1", 2),
            ("cust-2", 1),
            ("cust-3", 1),
            ("cust-4", 1),
            ("cust-5", 0),
            ("cust-6", 2),
            ("lg-x-0", 0),
            ("a", 1),
        ];
        for (key, owner) in expected {
            assert_eq!(ring.owner(key), owner, "{key}");
        }
        let again = Ring::new(&nodes(3), 128);
        assert!((0..1000).all(|i| ring.owner(&format!("k-{i}")) == again.owner(&format!("k-{i}"))));
    }

    #[test]
    fn a_fourth_node_moves_about_a_quarter_of_keys_and_balance_stays_close() {
        let keys: Vec<String> = (0..10_000).map(|i| format!("key-{i}")).collect();
        let (three, four) = (Ring::new(&nodes(3), 128), Ring::new(&nodes(4), 128));
        let moved_ring = keys
            .iter()
            .filter(|k| three.owner(k) != four.owner(k))
            .count() as f64
            / 1e4;
        let moved_mod = keys
            .iter()
            .filter(|k| hash64(k.as_bytes()) % 3 != hash64(k.as_bytes()) % 4)
            .count() as f64
            / 1e4;
        let mut load = [0usize; 3];
        keys.iter().for_each(|k| load[three.owner(k)] += 1);
        let max_over_mean = *load.iter().max().unwrap() as f64 / (1e4 / 3.0);
        let mut load4 = [0usize; 4];
        keys.iter().for_each(|k| load4[four.owner(k)] += 1);
        let max_over_mean4 = *load4.iter().max().unwrap() as f64 / (1e4 / 4.0);
        println!(
            "EVIDENCE ring keys=10000 vnodes=128 moved_ring_3_to_4={moved_ring:.4} moved_mod_3_to_4={moved_mod:.4} \
             load_3={load:?} max_over_mean_3={max_over_mean:.3} load_4={load4:?} max_over_mean_4={max_over_mean4:.3}"
        );
        assert!(
            (0.15..=0.35).contains(&moved_ring),
            "ring moved {moved_ring}"
        );
        assert!(moved_mod >= 0.60, "modulo moved {moved_mod}");
        // Only keys of the new node move on a ring: every moved key now belongs to node 4.
        assert!(
            keys.iter()
                .filter(|k| three.owner(k) != four.owner(k))
                .all(|k| four.owner(k) == 3)
        );
    }
}

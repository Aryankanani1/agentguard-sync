//! Latency percentiles (nearest-rank) for the load generator's report.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Percentiles {
    pub p50: u64,
    pub p99: u64,
    pub p999: u64,
    pub max: u64,
}

impl Percentiles {
    /// Sorts `samples` in place; `None` when there are none.
    pub fn from(samples: &mut [u64]) -> Option<Self> {
        if samples.is_empty() {
            return None;
        }
        samples.sort_unstable();
        let rank = |q: f64| {
            let i = (q * samples.len() as f64).ceil() as usize;
            samples[i.clamp(1, samples.len()) - 1]
        };
        Some(Self {
            p50: rank(0.50),
            p99: rank(0.99),
            p999: rank(0.999),
            max: samples[samples.len() - 1],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles_use_the_nearest_rank() {
        let mut v: Vec<u64> = (1..=100).rev().collect();
        let p = Percentiles::from(&mut v).unwrap();
        assert_eq!((p.p50, p.p99, p.p999, p.max), (50, 99, 100, 100));
    }

    #[test]
    fn small_samples_and_empty_input() {
        let mut one = vec![7];
        assert_eq!(Percentiles::from(&mut one).unwrap().p99, 7);
        assert!(Percentiles::from(&mut Vec::new()).is_none());
    }
}

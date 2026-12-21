//! Reproducible random number generation.

use rand::SeedableRng;

pub type StatRng = rand_chacha::ChaCha8Rng;

pub const DEFAULT_SEED: u64 = 20_260_101;

/// Independent, reproducible generator for a `(seed, stream)` pair.
pub fn seeded_rng(seed: u64, stream: u64) -> StatRng {
    let mut rng = StatRng::seed_from_u64(seed);
    rng.set_stream(stream);
    rng
}

/// Uniform variate in the open interval (0, 1), safe for inverse-CDF sampling.
pub fn open_uniform(rng: &mut StatRng) -> f64 {
    use rand::Rng;
    ((rng.next_u64() >> 12) as f64 + 0.5) / (1u64 << 52) as f64
}

/// Deterministic Fisher-Yates shuffle.
pub fn shuffle<T>(items: &mut [T], rng: &mut StatRng) {
    for i in (1..items.len()).rev() {
        let j = (open_uniform(rng) * (i + 1) as f64) as usize;
        items.swap(i, j.min(i));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_seed_same_sequence_and_streams_differ() {
        let draw = |seed, stream| {
            let mut r = seeded_rng(seed, stream);
            (0..5).map(|_| open_uniform(&mut r)).collect::<Vec<_>>()
        };
        assert_eq!(draw(7, 0), draw(7, 0));
        assert_ne!(draw(7, 0), draw(7, 1));
        assert!(draw(7, 0).iter().all(|u| *u > 0.0 && *u < 1.0));
    }

    #[test]
    fn shuffle_is_a_permutation() {
        let mut v: Vec<usize> = (0..100).collect();
        shuffle(&mut v, &mut seeded_rng(1, 0));
        assert_ne!(v, (0..100).collect::<Vec<_>>());
        v.sort_unstable();
        assert_eq!(v, (0..100).collect::<Vec<_>>());
    }
}

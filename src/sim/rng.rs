/// SplitMix64 finalizer. Used for seeded, reproducible bench traces and forced hit rates.
pub fn mix64(value: u64) -> u64 {
    let mut z = value.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    return z ^ (z >> 31);
}

/// Small deterministic generator. The bench must not depend on the `rand` version.
pub struct SplitMix {
    state: u64,
}

impl SplitMix {
    pub fn new(seed: u64) -> Self {
        return Self { state: seed };
    }

    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        return mix64(self.state);
    }

    /// Uniform in [0, 1).
    pub fn unit(&mut self) -> f64 {
        return (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64;
    }

    /// Uniform in [low, high).
    pub fn range(
        &mut self,
        low: f64,
        high: f64,
    ) -> f64 {
        return low + (high - low) * self.unit();
    }
}

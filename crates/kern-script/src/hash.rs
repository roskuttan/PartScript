//! 128-bit content hash: SipHash-2-4 with 128-bit output (Aumasson and Bernstein,
//! "SipHash: a fast short-input PRF", 2012), fed 64-bit words. The key is fixed, so a
//! hash is the same in every process.

#[derive(Clone)]
pub struct Hasher {
    v: [u64; 4],
    words: u64,
}

fn round(v: &mut [u64; 4]) {
    v[0] = v[0].wrapping_add(v[1]);
    v[1] = v[1].rotate_left(13) ^ v[0];
    v[0] = v[0].rotate_left(32);
    v[2] = v[2].wrapping_add(v[3]);
    v[3] = v[3].rotate_left(16) ^ v[2];
    v[0] = v[0].wrapping_add(v[3]);
    v[3] = v[3].rotate_left(21) ^ v[0];
    v[2] = v[2].wrapping_add(v[1]);
    v[1] = v[1].rotate_left(17) ^ v[2];
    v[2] = v[2].rotate_left(32);
}

impl Hasher {
    /// `tag` separates domains, so an op and a feature id never share a hash.
    pub fn new(tag: &str) -> Self {
        let mut h = Self::keyed(0x0706_0504_0302_0100, 0x0f0e_0d0c_0b0a_0908);
        h.str(tag);
        h
    }

    fn keyed(k0: u64, k1: u64) -> Self {
        let v = [k0 ^ 0x736f_6d65_7073_6575, k1 ^ 0x646f_7261_6e64_6f6d ^ 0xee, k0 ^ 0x6c79_6765_6e65_7261, k1 ^ 0x7465_6462_7974_6573];
        Self { v, words: 0 }
    }

    pub fn u64(&mut self, m: u64) -> &mut Self {
        self.v[3] ^= m;
        round(&mut self.v);
        round(&mut self.v);
        self.v[0] ^= m;
        self.words = self.words.wrapping_add(1);
        self
    }
    pub fn u128(&mut self, m: u128) -> &mut Self { self.u64(m as u64).u64((m >> 64) as u64) }
    pub fn f64(&mut self, x: f64) -> &mut Self { self.u64(x.to_bits()) }
    pub fn bytes(&mut self, b: &[u8]) -> &mut Self {
        self.u64(b.len() as u64);
        for c in b.chunks(8) {
            let mut w = [0u8; 8];
            w[..c.len()].copy_from_slice(c);
            self.u64(u64::from_le_bytes(w));
        }
        self
    }
    pub fn str(&mut self, s: &str) -> &mut Self { self.bytes(s.as_bytes()) }

    pub fn finish(&self) -> u128 {
        let mut h = self.clone();
        // The byte count, mod 256, in the top byte of the last word, as in the paper.
        h.u64((self.words.wrapping_mul(8) & 0xff) << 56);
        let mut v = h.v;
        v[2] ^= 0xee;
        (0..4).for_each(|_| round(&mut v));
        let lo = v[0] ^ v[1] ^ v[2] ^ v[3];
        v[1] ^= 0xdd;
        (0..4).for_each(|_| round(&mut v));
        u128::from(lo) | u128::from(v[0] ^ v[1] ^ v[2] ^ v[3]) << 64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_published_vector() {
        // First entry of the reference vectors (empty input, key 00..0f).
        let want = [0xa3, 0x81, 0x7f, 0x04, 0xba, 0x25, 0xa8, 0xe6, 0x6d, 0xf6, 0x72, 0x14, 0xc7, 0x55, 0x02, 0x93];
        assert_eq!(Hasher::keyed(0x0706_0504_0302_0100, 0x0f0e_0d0c_0b0a_0908).finish().to_le_bytes(), want);
    }

    #[test]
    fn length_and_order_matter() {
        let h = |f: &dyn Fn(&mut Hasher)| { let mut h = Hasher::new("t"); f(&mut h); h.finish() };
        assert_ne!(h(&|h| { h.str("ab").str("c"); }), h(&|h| { h.str("a").str("bc"); }));
        assert_ne!(h(&|h| { h.f64(1.0).f64(2.0); }), h(&|h| { h.f64(2.0).f64(1.0); }));
    }
}

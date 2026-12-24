//! Packs data for PNG and 3MF files.

/// The checksum of PNG and zip files.
pub fn crc(d: &[u8]) -> u32 {
    !d.iter().fold(!0u32, |c, b| (0..8).fold(c ^ u32::from(*b), |c, _| if c & 1 == 1 { c >> 1 ^ 0xedb8_8320 } else { c >> 1 }))
}

/// Bits from the lowest up, as deflate wants them.
#[derive(Default)]
struct Bits { out: Vec<u8>, now: u32, n: u32 }

impl Bits {
    fn put(&mut self, v: u32, n: u32) {
        self.now |= v << self.n;
        self.n += n;
        while self.n >= 8 { self.out.push(self.now as u8); self.now >>= 8; self.n -= 8; }
    }
    /// Codes go in from their highest bit.
    fn code(&mut self, v: u32, n: u32) { self.put(v.reverse_bits() >> (32 - n), n); }
    /// A byte, the end, or a length, in the fixed code.
    fn symbol(&mut self, s: u32) {
        match s { 0..=143 => self.code(0x30 + s, 8), 144..=255 => self.code(0x190 + s - 144, 9), 256..=279 => self.code(s - 256, 7), _ => self.code(0xc0 + s - 280, 8) }
    }
}

/// Zlib data: repeats within the last 32 KB, in the fixed code of deflate.
pub fn zlib(d: &[u8]) -> Vec<u8> {
    const NONE: usize = usize::MAX;
    /// Tries for a longer repeat.
    const TRIES: usize = 24;
    /// So far back a repeat may lie.
    const NEAR: usize = 32768;
    // Length or distance to its symbol: the first value of each symbol and its further bits.
    let table = |base: usize, group: usize, n: usize| { let mut v = vec![]; let mut at = base; for i in 0..n { let extra = (i / group).saturating_sub(1) as u32; v.push((at, extra)); at += 1 << extra; } v };
    let (mut lens, dists) = (table(3, 4, 28), table(1, 2, 30));
    lens.push((258, 0));
    let find = |t: &[(usize, u32)], x: usize| { let i = t.partition_point(|e| e.0 <= x) - 1; (i as u32, (x - t[i].0) as u32, t[i].1) };
    let mut b = Bits { out: vec![0x78, 0x01], ..Bits::default() };
    // The last block, with the fixed code.
    b.put(1, 1);
    b.put(1, 2);
    let hash = |i: usize| (u32::from_le_bytes([d[i], d[i + 1], d[i + 2], 0]).wrapping_mul(0x9e37_79b1) >> 17) as usize;
    let (mut head, mut prev) = (vec![NONE; 1 << 15], vec![NONE; NEAR]);
    let mut i = 0;
    while i < d.len() {
        let (mut len, mut from) = (0, 0);
        if i + 3 <= d.len() {
            let (mut j, most) = (head[hash(i)], (d.len() - i).min(258));
            for _ in 0..TRIES {
                if j == NONE || i - j > NEAR || len == most { break; }
                let n = (0..most).take_while(|k| d[j + k] == d[i + k]).count();
                if n > len { (len, from) = (n, j); }
                j = prev[j % NEAR];
            }
        }
        let step = if len >= 3 {
            let (s, x, n) = find(&lens, len);
            b.symbol(257 + s);
            b.put(x, n);
            let (s, x, n) = find(&dists, i - from);
            b.code(s, 5);
            b.put(x, n);
            len
        } else { b.symbol(d[i].into()); 1 };
        for k in i..i + step { if k + 3 <= d.len() { let h = hash(k); prev[k % NEAR] = head[h]; head[h] = k; } }
        i += step;
    }
    b.symbol(256);
    b.put(0, 7);
    let (x, y) = d.iter().fold((1u32, 0u32), |(x, y), c| { let x = (x + u32::from(*c)) % 65521; (x, (y + x) % 65521) });
    b.out.extend((y << 16 | x).to_be_bytes());
    b.out
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Reads one block in the fixed code.
    pub fn unpack(d: &[u8]) -> Vec<u8> {
        let mut at = 16;
        let mut bit = || { let b = u32::from(d[at / 8] >> (at % 8) & 1); at += 1; b };
        assert_eq!([bit(), bit(), bit()], [1, 1, 0]);
        let mut out: Vec<u8> = vec![];
        loop {
            let mut c = (0..7).fold(0, |c, _| c << 1 | bit());
            let s = if c < 24 { 256 + c } else { c = c << 1 | bit(); match c { 48..=191 => c - 48, 192..=199 => 280 + c - 192, _ => (c << 1 | bit()) - 400 + 144 } };
            if s < 256 { out.push(s as u8); continue; }
            if s == 256 { return out; }
            let more = |s: u32, base: usize, group: u32, bit: &mut dyn FnMut() -> u32| { let e = |i: u32| (i / group).saturating_sub(1); base + (0..s).map(|i| 1usize << e(i)).sum::<usize>() + (0..e(s)).fold(0, |x, k| x | (bit() as usize) << k) };
            let n = if s == 285 { 258 } else { more(s - 257, 3, 4, &mut bit) };
            let k = (0..5).fold(0, |c, _| c << 1 | bit());
            let far = more(k, 1, 2, &mut bit);
            for _ in 0..n { out.push(out[out.len() - far]); }
        }
    }

    #[test]
    fn packed_data_comes_back() {
        let noise: Vec<u8> = (0..70_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        let mut far = noise[..500].to_vec();
        far.extend(vec![7; 32_000]);
        far.extend(&noise[..500]);
        for d in [vec![], vec![5], vec![0; 100_000], noise, far, b"abcabcabcabcabcabd".to_vec()] { assert!(unpack(&zlib(&d)) == d, "{} bytes", d.len()); }
        assert_eq!(crc(b"IEND"), 0xae42_6082);
        assert!(zlib(&vec![0; 100_000]).len() < 1000);
    }
}

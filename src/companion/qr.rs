//! A small QR code encoder for the pairing code: byte mode only, error correction level M (or L if
//! M won't fit), versions 1 to 15. That covers up to 412 bytes, far more than a pairing link needs.
//! Written from ISO/IEC 18004; it picks the mask with the lowest penalty like any reader expects.

const MAX_VERSION: usize = 15;

/// Error-correction codewords per block, for versions 1–15, at levels L and M.
const ECC_PER_BLOCK: [[usize; MAX_VERSION]; 2] = [
    [7, 10, 15, 20, 26, 18, 20, 24, 30, 18, 20, 24, 26, 30, 22],
    [10, 16, 26, 18, 24, 16, 18, 22, 22, 26, 30, 22, 22, 24, 24],
];
/// Number of error-correction blocks, for versions 1–15, at levels L and M.
const BLOCKS: [[usize; MAX_VERSION]; 2] = [
    [1, 1, 1, 1, 1, 2, 2, 2, 2, 4, 4, 4, 4, 4, 6],
    [1, 1, 1, 2, 2, 4, 4, 4, 5, 5, 5, 8, 9, 9, 10],
];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Level {
    L,
    M,
}

impl Level {
    fn row(self) -> usize {
        self as usize
    }
    /// The two bits the format information carries for this level.
    fn bits(self) -> u32 {
        match self {
            Level::L => 1,
            Level::M => 0,
        }
    }
}

/// A finished QR code: `size` × `size` modules, true for dark.
pub struct Qr {
    pub size: usize,
    modules: Vec<bool>,
}

impl Qr {
    pub fn dark(&self, x: usize, y: usize) -> bool {
        self.modules[y * self.size + x]
    }

    /// Encode `data`, or None if it's too long for version 15.
    pub fn encode(data: &[u8]) -> Option<Qr> {
        let (version, level) = [Level::M, Level::L]
            .into_iter()
            .find_map(|level| (1..=MAX_VERSION).find(|&v| data_bits(v, level) >= 4 + count_bits(v) + data.len() * 8).map(|v| (v, level)))?;
        let codewords = add_ecc(&pack(data, version, level), version, level);
        let mut best: Option<(u32, Qr)> = None;
        for mask in 0..8 {
            let mut grid = Grid::new(version);
            grid.draw_function_patterns(version);
            grid.draw_data(&codewords);
            grid.apply_mask(mask);
            grid.draw_format(level, mask);
            let qr = Qr { size: grid.size, modules: grid.dark };
            let score = penalty(&qr);
            if best.as_ref().is_none_or(|(s, _)| score < *s) {
                best = Some((score, qr));
            }
        }
        best.map(|(_, qr)| qr)
    }
}

fn count_bits(version: usize) -> usize {
    if version <= 9 { 8 } else { 16 }
}

/// Modules left for data and error correction once the function patterns are drawn.
fn raw_modules(v: usize) -> usize {
    let mut n = (16 * v + 128) * v + 64;
    if v >= 2 {
        let align = v / 7 + 2;
        n -= (25 * align - 10) * align - 55;
        if v >= 7 {
            n -= 36;
        }
    }
    n
}

fn data_codewords(v: usize, level: Level) -> usize {
    raw_modules(v) / 8 - ECC_PER_BLOCK[level.row()][v - 1] * BLOCKS[level.row()][v - 1]
}

fn data_bits(v: usize, level: Level) -> usize {
    data_codewords(v, level) * 8
}

/// Mode, length, the bytes, a terminator and padding, as data codewords.
fn pack(data: &[u8], version: usize, level: Level) -> Vec<u8> {
    let mut bits: Vec<bool> = Vec::new();
    let mut push = |value: u32, n: usize| (0..n).rev().for_each(|i| bits.push(value >> i & 1 == 1));
    push(0b0100, 4);
    push(data.len() as u32, count_bits(version));
    data.iter().for_each(|&b| push(b as u32, 8));
    let capacity = data_bits(version, level);
    let terminator = (capacity - bits.len()).min(4);
    bits.extend(std::iter::repeat_n(false, terminator));
    while bits.len() % 8 != 0 {
        bits.push(false);
    }
    let mut out: Vec<u8> = bits.chunks(8).map(|c| c.iter().fold(0u8, |b, &bit| b << 1 | bit as u8)).collect();
    for pad in [0xEC, 0x11].into_iter().cycle() {
        if out.len() >= capacity / 8 {
            break;
        }
        out.push(pad);
    }
    out
}

/// Split into blocks, add Reed–Solomon codewords to each, and interleave them.
fn add_ecc(data: &[u8], version: usize, level: Level) -> Vec<u8> {
    let blocks = BLOCKS[level.row()][version - 1];
    let ecc = ECC_PER_BLOCK[level.row()][version - 1];
    let raw = raw_modules(version) / 8;
    let short = blocks - raw % blocks;
    let short_len = raw / blocks - ecc;
    let divisor = generator(ecc);
    let mut split: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    let mut at = 0;
    for i in 0..blocks {
        let len = short_len + usize::from(i >= short);
        let block = data[at..at + len].to_vec();
        at += len;
        let rem = remainder(&block, &divisor);
        split.push((block, rem));
    }
    let mut out = Vec::with_capacity(raw);
    for i in 0..=short_len {
        for (block, _) in &split {
            if let Some(&b) = block.get(i) {
                out.push(b);
            }
        }
    }
    for i in 0..ecc {
        for (_, rem) in &split {
            out.push(rem[i]);
        }
    }
    out
}

/// Multiply in GF(2^8) with the QR polynomial x^8 + x^4 + x^3 + x^2 + 1.
fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut out = 0u8;
    while b != 0 {
        if b & 1 != 0 {
            out ^= a;
        }
        let carry = a & 0x80 != 0;
        a <<= 1;
        if carry {
            a ^= 0x1D;
        }
        b >>= 1;
    }
    out
}

/// The generator polynomial of the given degree (leading 1 left off), highest power first.
fn generator(degree: usize) -> Vec<u8> {
    let mut poly = vec![0u8; degree];
    poly[degree - 1] = 1;
    let mut root = 1u8;
    for _ in 0..degree {
        for j in 0..degree {
            poly[j] = gf_mul(poly[j], root);
            if j + 1 < degree {
                poly[j] ^= poly[j + 1];
            }
        }
        root = gf_mul(root, 2);
    }
    poly
}

fn remainder(data: &[u8], divisor: &[u8]) -> Vec<u8> {
    let mut rem = vec![0u8; divisor.len()];
    for &b in data {
        let factor = b ^ rem[0];
        rem.remove(0);
        rem.push(0);
        for (r, &d) in rem.iter_mut().zip(divisor) {
            *r ^= gf_mul(d, factor);
        }
    }
    rem
}

struct Grid {
    size: usize,
    dark: Vec<bool>,
    /// Finder, timing, alignment and format modules, which data and masks skip.
    function: Vec<bool>,
}

impl Grid {
    fn new(version: usize) -> Self {
        let size = version * 4 + 17;
        Self { size, dark: vec![false; size * size], function: vec![false; size * size] }
    }

    fn set(&mut self, x: usize, y: usize, dark: bool) {
        let i = y * self.size + x;
        self.dark[i] = dark;
        self.function[i] = true;
    }

    fn draw_function_patterns(&mut self, version: usize) {
        let size = self.size;
        for i in 0..size {
            self.set(6, i, i % 2 == 0);
            self.set(i, 6, i % 2 == 0);
        }
        for (cx, cy) in [(3, 3), (size - 4, 3), (3, size - 4)] {
            self.finder(cx, cy);
        }
        let align = alignment_positions(version);
        let last = align.len().saturating_sub(1);
        for (i, &x) in align.iter().enumerate() {
            for (j, &y) in align.iter().enumerate() {
                // Not on top of the three finders.
                if (i == 0 && j == 0) || (i == 0 && j == last) || (i == last && j == 0) {
                    continue;
                }
                for dy in -2i32..=2 {
                    for dx in -2i32..=2 {
                        let ring = dx.abs().max(dy.abs());
                        self.set((x as i32 + dx) as usize, (y as i32 + dy) as usize, ring != 1);
                    }
                }
            }
        }
        // Reserve the format areas (drawn for real once the mask is chosen).
        self.draw_format(Level::M, 0);
        if version >= 7 {
            let mut rem = version as u32;
            for _ in 0..12 {
                rem = (rem << 1) ^ ((rem >> 11) * 0x1F25);
            }
            let bits = (version as u32) << 12 | rem;
            for i in 0..18 {
                let bit = bits >> i & 1 == 1;
                let (a, b) = (size - 11 + i % 3, i / 3);
                self.set(a, b, bit);
                self.set(b, a, bit);
            }
        }
    }

    /// A finder pattern and its light separator, centred on (cx, cy).
    fn finder(&mut self, cx: usize, cy: usize) {
        for dy in -4i32..=4 {
            for dx in -4i32..=4 {
                let (x, y) = (cx as i32 + dx, cy as i32 + dy);
                if x < 0 || y < 0 || x >= self.size as i32 || y >= self.size as i32 {
                    continue;
                }
                let ring = dx.abs().max(dy.abs());
                self.set(x as usize, y as usize, ring != 2 && ring != 4);
            }
        }
    }

    fn draw_format(&mut self, level: Level, mask: u32) {
        let data = level.bits() << 3 | mask;
        let mut rem = data;
        for _ in 0..10 {
            rem = (rem << 1) ^ ((rem >> 9) * 0x537);
        }
        let bits = (data << 10 | rem) ^ 0x5412;
        let bit = |i: usize| bits >> i & 1 == 1;
        let size = self.size;
        // Around the top-left finder.
        for i in 0..=5 {
            self.set(8, i, bit(i));
        }
        self.set(8, 7, bit(6));
        self.set(8, 8, bit(7));
        self.set(7, 8, bit(8));
        for i in 9..15 {
            self.set(14 - i, 8, bit(i));
        }
        // The copy split between the other two finders.
        for i in 0..8 {
            self.set(size - 1 - i, 8, bit(i));
        }
        for i in 8..15 {
            self.set(8, size - 15 + i, bit(i));
        }
        self.set(8, size - 8, true);
    }

    /// Lay the codewords in the zigzag: two columns at a time from the right, up then down.
    fn draw_data(&mut self, codewords: &[u8]) {
        let size = self.size;
        let total = codewords.len() * 8;
        let mut i = 0;
        let mut right = size as i32 - 1;
        while right >= 1 {
            if right == 6 {
                right = 5;
            }
            for vert in 0..size {
                for j in 0..2 {
                    let x = right as usize - j;
                    let upward = (right + 1) & 2 == 0;
                    let y = if upward { size - 1 - vert } else { vert };
                    if !self.function[y * size + x] && i < total {
                        self.dark[y * size + x] = codewords[i / 8] >> (7 - i % 8) & 1 == 1;
                        i += 1;
                    }
                }
            }
            right -= 2;
        }
    }

    fn apply_mask(&mut self, mask: u32) {
        for y in 0..self.size {
            for x in 0..self.size {
                let flip = match mask {
                    0 => (x + y) % 2 == 0,
                    1 => y % 2 == 0,
                    2 => x % 3 == 0,
                    3 => (x + y) % 3 == 0,
                    4 => (x / 3 + y / 2) % 2 == 0,
                    5 => x * y % 2 + x * y % 3 == 0,
                    6 => (x * y % 2 + x * y % 3) % 2 == 0,
                    _ => ((x + y) % 2 + x * y % 3) % 2 == 0,
                };
                let i = y * self.size + x;
                if flip && !self.function[i] {
                    self.dark[i] = !self.dark[i];
                }
            }
        }
    }
}

fn alignment_positions(version: usize) -> Vec<usize> {
    if version == 1 {
        return Vec::new();
    }
    let count = version / 7 + 2;
    let size = version * 4 + 17;
    let step = (version * 4 + count * 2 + 1) / (count * 2 - 2) * 2;
    let mut out: Vec<usize> = (0..count - 1).map(|i| size - 7 - i * step).collect();
    out.push(6);
    out.reverse();
    out
}

/// The standard's penalty score: runs, 2×2 blocks, finder look-alikes and dark balance.
fn penalty(qr: &Qr) -> u32 {
    let n = qr.size;
    let mut score = 0u32;
    let line = |i: usize, j: usize, by_row: bool| if by_row { qr.dark(j, i) } else { qr.dark(i, j) };
    for by_row in [true, false] {
        for i in 0..n {
            let mut run = 1;
            for j in 1..n {
                if line(i, j, by_row) == line(i, j - 1, by_row) {
                    run += 1;
                    if run == 5 {
                        score += 3;
                    } else if run > 5 {
                        score += 1;
                    }
                } else {
                    run = 1;
                }
            }
            let pattern = [true, false, true, true, true, false, true];
            for j in 0..n.saturating_sub(6) {
                if (0..7).all(|k| line(i, j + k, by_row) == pattern[k]) {
                    let light = |a: i32, b: i32| (a..b).all(|k| k < 0 || k >= n as i32 || !line(i, k as usize, by_row));
                    if light(j as i32 - 4, j as i32) || light(j as i32 + 7, j as i32 + 11) {
                        score += 40;
                    }
                }
            }
        }
    }
    for y in 0..n - 1 {
        for x in 0..n - 1 {
            let c = qr.dark(x, y);
            if c == qr.dark(x + 1, y) && c == qr.dark(x, y + 1) && c == qr.dark(x + 1, y + 1) {
                score += 3;
            }
        }
    }
    let dark = qr.modules.iter().filter(|&&d| d).count() as i64;
    let total = (n * n) as i64;
    let k = ((dark * 20 - total * 10).abs() + total - 1) / total - 1;
    score + k.max(0) as u32 * 10
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capacities_match_the_standard() {
        // Data codewords from the standard's table (7-M is 124; its 122 bytes leave room for the header).
        assert_eq!(data_codewords(1, Level::M), 16);
        assert_eq!(data_codewords(7, Level::M), 124);
        assert_eq!(data_codewords(10, Level::M), 216);
        assert_eq!(data_codewords(15, Level::M), 415);
        assert_eq!(data_codewords(15, Level::L), 523);
    }

    #[test]
    fn generator_degree_7() {
        // x^7 + 127x^6 + 122x^5 + 154x^4 + 164x^3 + 11x^2 + 68x + 117, from the standard.
        assert_eq!(generator(7), vec![127, 122, 154, 164, 11, 68, 117]);
    }

    #[test]
    fn alignment_matches_the_standard() {
        assert_eq!(alignment_positions(2), vec![6, 18]);
        assert_eq!(alignment_positions(7), vec![6, 22, 38]);
        assert_eq!(alignment_positions(15), vec![6, 26, 48, 70]);
    }

    #[test]
    fn pairing_link_fits() {
        let link = format!("brim://pair?v=1&h=192.168.100.200,10.10.10.10&p=47821&k={}&s={}&n=DESKTOP-ABCDEFG", "A".repeat(86), "B".repeat(22));
        let qr = Qr::encode(link.as_bytes()).unwrap();
        assert!(qr.size <= 15 * 4 + 17);
        // Finder corners are dark.
        assert!(qr.dark(0, 0) && qr.dark(qr.size - 1, 0) && qr.dark(0, qr.size - 1));
    }

    /// Writes codes of several lengths to `BRIM_QR_DUMP` (a folder) for an outside decoder to read.
    #[test]
    #[ignore]
    fn dump_for_a_decoder() {
        let dir = std::env::var("BRIM_QR_DUMP").expect("BRIM_QR_DUMP");
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let b64 = |n: usize, next: &mut dyn FnMut() -> u64| -> String {
            (0..n).map(|_| b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"[(next() % 64) as usize] as char).collect()
        };
        let mut texts: Vec<String> = [1, 10, 17, 40, 100, 150, 200, 300, 400, 500].iter().map(|&len| (0..len).map(|i| (b'!' + (i * 7 % 90) as u8) as char).collect()).collect();
        // Pairing links like the real ones, with random keys and secrets.
        for _ in 0..60 {
            texts.push(format!("brim://pair?v=1&h=127.0.0.1&p=47821&k={}&s={}&n=VANTA", b64(86, &mut next), b64(22, &mut next)));
        }
        for (len, text) in texts.into_iter().enumerate() {
            let qr = Qr::encode(text.as_bytes()).unwrap();
            let rows: Vec<String> = (0..qr.size).map(|y| (0..qr.size).map(|x| if qr.dark(x, y) { '1' } else { '0' }).collect()).collect();
            std::fs::write(format!("{dir}/{len}.txt"), format!("{text}
{}", rows.join("
"))).unwrap();
        }
    }
}

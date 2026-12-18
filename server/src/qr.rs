//! Self-contained ISO/IEC 18004 QR Code generator (Byte mode, ECC Level M, Versions 1..=10)
//! producing crisp inline SVG markup with zero external dependencies.

/// Render `data` as a scannable QR code SVG string (ECC Level M, 4-module quiet zone).
pub fn render_svg(data: &str) -> Result<String, String> {
    let qr = QrCode::encode_bytes(data.as_bytes())?;
    Ok(qr.to_svg(4))
}

#[derive(Debug, Clone)]
pub struct QrCode {
    size: usize,
    modules: Vec<bool>,
}

#[derive(Clone, Copy)]
struct VersionSpec {
    version: u8,
    total_codewords: usize,
    ec_per_block: usize,
    g1_blocks: usize,
    g1_data: usize,
    g2_blocks: usize,
    g2_data: usize,
    alignment: &'static [usize],
    version_bits: Option<u32>,
}

const VERSIONS_M: &[VersionSpec] = &[
    VersionSpec {
        version: 1,
        total_codewords: 26,
        ec_per_block: 10,
        g1_blocks: 1,
        g1_data: 16,
        g2_blocks: 0,
        g2_data: 0,
        alignment: &[],
        version_bits: None,
    },
    VersionSpec {
        version: 2,
        total_codewords: 44,
        ec_per_block: 16,
        g1_blocks: 1,
        g1_data: 28,
        g2_blocks: 0,
        g2_data: 0,
        alignment: &[6, 18],
        version_bits: None,
    },
    VersionSpec {
        version: 3,
        total_codewords: 70,
        ec_per_block: 26,
        g1_blocks: 1,
        g1_data: 44,
        g2_blocks: 0,
        g2_data: 0,
        alignment: &[6, 22],
        version_bits: None,
    },
    VersionSpec {
        version: 4,
        total_codewords: 100,
        ec_per_block: 18,
        g1_blocks: 2,
        g1_data: 32,
        g2_blocks: 0,
        g2_data: 0,
        alignment: &[6, 26],
        version_bits: None,
    },
    VersionSpec {
        version: 5,
        total_codewords: 134,
        ec_per_block: 24,
        g1_blocks: 2,
        g1_data: 43,
        g2_blocks: 0,
        g2_data: 0,
        alignment: &[6, 30],
        version_bits: None,
    },
    VersionSpec {
        version: 6,
        total_codewords: 172,
        ec_per_block: 16,
        g1_blocks: 4,
        g1_data: 27,
        g2_blocks: 0,
        g2_data: 0,
        alignment: &[6, 34],
        version_bits: None,
    },
    VersionSpec {
        version: 7,
        total_codewords: 196,
        ec_per_block: 18,
        g1_blocks: 4,
        g1_data: 31,
        g2_blocks: 0,
        g2_data: 0,
        alignment: &[6, 22, 38],
        version_bits: Some(0x07C94),
    },
    VersionSpec {
        version: 8,
        total_codewords: 242,
        ec_per_block: 22,
        g1_blocks: 2,
        g1_data: 38,
        g2_blocks: 2,
        g2_data: 39,
        alignment: &[6, 24, 42],
        version_bits: Some(0x085BC),
    },
    VersionSpec {
        version: 9,
        total_codewords: 292,
        ec_per_block: 22,
        g1_blocks: 3,
        g1_data: 36,
        g2_blocks: 2,
        g2_data: 37,
        alignment: &[6, 26, 46],
        version_bits: Some(0x09A99),
    },
    VersionSpec {
        version: 10,
        total_codewords: 346,
        ec_per_block: 26,
        g1_blocks: 4,
        g1_data: 43,
        g2_blocks: 1,
        g2_data: 44,
        alignment: &[6, 28, 50],
        version_bits: Some(0x0A4D3),
    },
];

impl QrCode {
    pub fn encode_bytes(data: &[u8]) -> Result<Self, String> {
        let spec = select_version(data.len())
            .ok_or_else(|| format!("QR payload too large ({} bytes; max 213).", data.len()))?;
        let data_codewords = encode_byte_stream(data, spec);
        let interleaved = interleave_with_ec(&data_codewords, spec);

        let size = (spec.version as usize) * 4 + 17;
        let mut base = vec![false; size * size];
        let mut is_function = vec![false; size * size];

        draw_function_patterns(size, spec, &mut base, &mut is_function);
        place_codewords(size, &interleaved, &mut base, &is_function);

        let mut best_modules = Vec::new();
        let mut best_penalty = u32::MAX;

        for mask in 0..8u8 {
            let mut candidate = base.clone();
            apply_mask(size, mask, &mut candidate, &is_function);
            draw_format_bits(size, mask, &mut candidate);
            let penalty = penalty_score(size, &candidate);
            if penalty < best_penalty {
                best_penalty = penalty;
                best_modules = candidate;
            }
        }

        Ok(Self {
            size,
            modules: best_modules,
        })
    }

    pub fn size(&self) -> usize {
        self.size
    }

    pub fn get(&self, x: usize, y: usize) -> bool {
        self.modules[y * self.size + x]
    }

    pub fn to_svg(&self, quiet_zone: usize) -> String {
        let dim = self.size + quiet_zone * 2;
        let mut path = String::with_capacity(self.size * self.size * 6);
        for y in 0..self.size {
            for x in 0..self.size {
                if self.get(x, y) {
                    let px = x + quiet_zone;
                    let py = y + quiet_zone;
                    path.push_str(&format!("M{px},{py}h1v1h-1z"));
                }
            }
        }
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {dim} {dim}\" shape-rendering=\"crispEdges\" role=\"img\" aria-label=\"QR pairing code\"><rect width=\"100%\" height=\"100%\" fill=\"#ffffff\"/><path d=\"{path}\" fill=\"#000000\"/></svg>"
        )
    }
}

fn select_version(byte_len: usize) -> Option<&'static VersionSpec> {
    VERSIONS_M.iter().find(|spec| {
        let count_bits = if spec.version <= 9 { 8 } else { 16 };
        let needed_bits = 4 + count_bits + byte_len * 8;
        let capacity_bytes = spec.g1_blocks * spec.g1_data + spec.g2_blocks * spec.g2_data;
        needed_bits <= capacity_bytes * 8
    })
}

fn encode_byte_stream(data: &[u8], spec: &VersionSpec) -> Vec<u8> {
    let capacity_bytes = spec.g1_blocks * spec.g1_data + spec.g2_blocks * spec.g2_data;
    let capacity_bits = capacity_bytes * 8;

    let mut bits = Vec::with_capacity(capacity_bits);
    // Byte mode indicator: 0100
    push_bits(&mut bits, 0b0100, 4);
    let count_bits = if spec.version <= 9 { 8 } else { 16 };
    push_bits(&mut bits, data.len() as u32, count_bits);
    for &b in data {
        push_bits(&mut bits, b as u32, 8);
    }

    // Terminator (up to 4 zero bits)
    let terminator = (capacity_bits - bits.len()).min(4);
    push_bits(&mut bits, 0, terminator);

    // Pad to byte boundary
    while !bits.len().is_multiple_of(8) {
        bits.push(false);
    }

    let mut bytes = Vec::with_capacity(capacity_bytes);
    for chunk in bits.chunks_exact(8) {
        let mut val = 0u8;
        for &bit in chunk {
            val = (val << 1) | u8::from(bit);
        }
        bytes.push(val);
    }

    let mut pad_toggle = false;
    while bytes.len() < capacity_bytes {
        bytes.push(if pad_toggle { 0x11 } else { 0xEC });
        pad_toggle = !pad_toggle;
    }

    bytes
}

fn push_bits(bits: &mut Vec<bool>, val: u32, count: usize) {
    for shift in (0..count).rev() {
        bits.push(((val >> shift) & 1) != 0);
    }
}

fn interleave_with_ec(data: &[u8], spec: &VersionSpec) -> Vec<u8> {
    let mut blocks: Vec<&[u8]> = Vec::with_capacity(spec.g1_blocks + spec.g2_blocks);
    let mut offset = 0;
    for _ in 0..spec.g1_blocks {
        blocks.push(&data[offset..offset + spec.g1_data]);
        offset += spec.g1_data;
    }
    for _ in 0..spec.g2_blocks {
        blocks.push(&data[offset..offset + spec.g2_data]);
        offset += spec.g2_data;
    }

    let ec_blocks: Vec<Vec<u8>> = blocks
        .iter()
        .map(|block| rs_compute_ec(block, spec.ec_per_block))
        .collect();

    let max_data_len = spec.g1_data.max(spec.g2_data);
    let mut result = Vec::with_capacity(spec.total_codewords);
    for i in 0..max_data_len {
        for block in &blocks {
            if i < block.len() {
                result.push(block[i]);
            }
        }
    }
    for i in 0..spec.ec_per_block {
        for ec in &ec_blocks {
            result.push(ec[i]);
        }
    }
    result
}

fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut res = 0u8;
    for _ in 0..8 {
        if (b & 1) != 0 {
            res ^= a;
        }
        let hi = (a & 0x80) != 0;
        a <<= 1;
        if hi {
            a ^= 0x1D;
        }
        b >>= 1;
    }
    res
}

fn rs_generator(degree: usize) -> Vec<u8> {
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

fn rs_compute_ec(data: &[u8], degree: usize) -> Vec<u8> {
    let generator = rs_generator(degree);
    let mut rem = vec![0u8; degree];
    for &byte in data {
        let factor = byte ^ rem[0];
        rem.rotate_left(1);
        rem[degree - 1] = 0;
        for (r, &g) in rem.iter_mut().zip(generator.iter()) {
            *r ^= gf_mul(g, factor);
        }
    }
    rem
}

fn set_fn_module(
    size: usize,
    x: usize,
    y: usize,
    dark: bool,
    modules: &mut [bool],
    is_function: &mut [bool],
) {
    let idx = y * size + x;
    modules[idx] = dark;
    is_function[idx] = true;
}

fn draw_finder_pattern(
    size: usize,
    cx: isize,
    cy: isize,
    modules: &mut [bool],
    is_function: &mut [bool],
) {
    for dy in -4..=4 {
        for dx in -4..=4 {
            let x = cx + dx;
            let y = cy + dy;
            if x >= 0 && y >= 0 && (x as usize) < size && (y as usize) < size {
                let dist = dx.abs().max(dy.abs());
                let dark = dist != 2 && dist != 4;
                set_fn_module(size, x as usize, y as usize, dark, modules, is_function);
            }
        }
    }
}

fn draw_alignment_pattern(
    size: usize,
    cx: usize,
    cy: usize,
    modules: &mut [bool],
    is_function: &mut [bool],
) {
    for dy in -2isize..=2 {
        for dx in -2isize..=2 {
            let x = (cx as isize + dx) as usize;
            let y = (cy as isize + dy) as usize;
            let dist = dx.abs().max(dy.abs());
            let dark = dist != 1;
            set_fn_module(size, x, y, dark, modules, is_function);
        }
    }
}

fn draw_function_patterns(
    size: usize,
    spec: &VersionSpec,
    modules: &mut [bool],
    is_function: &mut [bool],
) {
    // Timing patterns
    for i in 0..size {
        let dark = i % 2 == 0;
        set_fn_module(size, 6, i, dark, modules, is_function);
        set_fn_module(size, i, 6, dark, modules, is_function);
    }

    // Finder patterns + separators
    draw_finder_pattern(size, 3, 3, modules, is_function);
    draw_finder_pattern(size, (size - 4) as isize, 3, modules, is_function);
    draw_finder_pattern(size, 3, (size - 4) as isize, modules, is_function);

    // Alignment patterns
    let align = spec.alignment;
    for (i, &cy) in align.iter().enumerate() {
        for (j, &cx) in align.iter().enumerate() {
            let overlaps_finder = (i == 0 && j == 0)
                || (i == 0 && j + 1 == align.len())
                || (i + 1 == align.len() && j == 0);
            if !overlaps_finder {
                draw_alignment_pattern(size, cx, cy, modules, is_function);
            }
        }
    }

    // Reserve format info areas (filled after masking)
    for i in 0..=5 {
        set_fn_module(size, 8, i, false, modules, is_function);
    }
    set_fn_module(size, 8, 7, false, modules, is_function);
    set_fn_module(size, 8, 8, false, modules, is_function);
    set_fn_module(size, 7, 8, false, modules, is_function);
    for i in 0..=5 {
        set_fn_module(size, 5 - i, 8, false, modules, is_function);
    }
    for i in 0..8 {
        set_fn_module(size, size - 1 - i, 8, false, modules, is_function);
    }
    for i in 0..7 {
        set_fn_module(size, 8, size - 7 + i, false, modules, is_function);
    }
    // Dark module
    set_fn_module(size, 8, size - 8, true, modules, is_function);

    // Version info for versions 7..=10
    if let Some(bits) = spec.version_bits {
        for i in 0..18 {
            let dark = ((bits >> i) & 1) != 0;
            let a = size - 11 + (i % 3);
            let b = i / 3;
            set_fn_module(size, a, b, dark, modules, is_function);
            set_fn_module(size, b, a, dark, modules, is_function);
        }
    }
}

fn draw_format_bits(size: usize, mask: u8, modules: &mut [bool]) {
    // ECC Level M format indicator is 0b00
    let data = u32::from(mask & 0b111);
    let mut rem = data << 10;
    for shift in (0..5).rev() {
        if ((rem >> (shift + 10)) & 1) != 0 {
            rem ^= 0x537 << shift;
        }
    }
    let bits = ((data << 10) | rem) ^ 0x5412;

    for i in 0..=5 {
        modules[i * size + 8] = ((bits >> i) & 1) != 0;
    }
    modules[7 * size + 8] = ((bits >> 6) & 1) != 0;
    modules[8 * size + 8] = ((bits >> 7) & 1) != 0;
    modules[8 * size + 7] = ((bits >> 8) & 1) != 0;
    for i in 9..15 {
        modules[8 * size + (14 - i)] = ((bits >> i) & 1) != 0;
    }

    for i in 0..8 {
        modules[8 * size + (size - 1 - i)] = ((bits >> i) & 1) != 0;
    }
    for i in 8..15 {
        modules[(size - 15 + i) * size + 8] = ((bits >> i) & 1) != 0;
    }
    modules[(size - 8) * size + 8] = true;
}

fn place_codewords(size: usize, data: &[u8], modules: &mut [bool], is_function: &[bool]) {
    let mut bit_idx = 0usize;
    let total_bits = data.len() * 8;
    let mut upward = true;

    let mut right = (size - 1) as isize;
    while right >= 1 {
        if right == 6 {
            right = 5;
        }
        for vert in 0..size {
            let y = if upward { size - 1 - vert } else { vert };
            for dx in 0..2 {
                let x = (right - dx) as usize;
                let idx = y * size + x;
                if !is_function[idx] {
                    let dark = if bit_idx < total_bits {
                        let byte = data[bit_idx / 8];
                        ((byte >> (7 - (bit_idx % 8))) & 1) != 0
                    } else {
                        false
                    };
                    modules[idx] = dark;
                    bit_idx += 1;
                }
            }
        }
        upward = !upward;
        right -= 2;
    }
}

fn apply_mask(size: usize, mask: u8, modules: &mut [bool], is_function: &[bool]) {
    for y in 0..size {
        for x in 0..size {
            let idx = y * size + x;
            if is_function[idx] {
                continue;
            }
            let invert = match mask {
                0 => (x + y).is_multiple_of(2),
                1 => y.is_multiple_of(2),
                2 => x.is_multiple_of(3),
                3 => (x + y).is_multiple_of(3),
                4 => (y / 2 + x / 3).is_multiple_of(2),
                5 => (x * y) % 2 + (x * y) % 3 == 0,
                6 => ((x * y) % 2 + (x * y) % 3).is_multiple_of(2),
                7 => ((x + y) % 2 + (x * y) % 3).is_multiple_of(2),
                _ => false,
            };
            if invert {
                modules[idx] = !modules[idx];
            }
        }
    }
}

fn penalty_score(size: usize, modules: &[bool]) -> u32 {
    let mut score = 0u32;

    // Rule 1: adjacent modules in row/column with same color
    for y in 0..size {
        let mut run_color = modules[y * size];
        let mut run_len = 1u32;
        for x in 1..size {
            let c = modules[y * size + x];
            if c == run_color {
                run_len += 1;
            } else {
                if run_len >= 5 {
                    score += 3 + (run_len - 5);
                }
                run_color = c;
                run_len = 1;
            }
        }
        if run_len >= 5 {
            score += 3 + (run_len - 5);
        }
    }
    for x in 0..size {
        let mut run_color = modules[x];
        let mut run_len = 1u32;
        for y in 1..size {
            let c = modules[y * size + x];
            if c == run_color {
                run_len += 1;
            } else {
                if run_len >= 5 {
                    score += 3 + (run_len - 5);
                }
                run_color = c;
                run_len = 1;
            }
        }
        if run_len >= 5 {
            score += 3 + (run_len - 5);
        }
    }

    // Rule 2: 2x2 blocks of same color
    for y in 0..size - 1 {
        for x in 0..size - 1 {
            let c = modules[y * size + x];
            if c == modules[y * size + x + 1]
                && c == modules[(y + 1) * size + x]
                && c == modules[(y + 1) * size + x + 1]
            {
                score += 3;
            }
        }
    }

    // Rule 4: balance of dark and light modules
    let dark_count = modules.iter().filter(|&&m| m).count();
    let total = modules.len();
    let k = ((dark_count * 20).abs_diff(total * 10)) / total;
    score += (k as u32) * 10;

    score
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_valid_svg_for_pairing_url() {
        let url =
            "https://nightly-journal.local:8000/?pair=AbCdEfGhIjKlMnOpQrStUvWxYz0123456789-_AbCdE";
        let qr = QrCode::encode_bytes(url.as_bytes()).unwrap();
        assert_eq!(qr.size(), 37); // Version 5 for ~86 bytes at ECC Level M
        // Top-left finder pattern center (3,3) is dark, separator (7,0) is light
        assert!(qr.get(3, 3));
        assert!(!qr.get(7, 0));

        let svg = render_svg(url).unwrap();
        assert!(svg.starts_with("<svg "));
        assert!(svg.contains("viewBox=\"0 0 45 45\""));
        assert!(svg.contains("<path d=\"M"));
        assert!(svg.ends_with("</svg>"));
    }

    #[test]
    fn rejects_payload_exceeding_version_10_capacity() {
        let huge = "a".repeat(250);
        assert!(render_svg(&huge).is_err());
    }
}

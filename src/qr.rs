use std::fmt::Write;

pub const QR_MAX_SIZE: usize = 41; // Version 6: 41x41, up to 106 UTF-8 bytes at EC Level M

struct QrVerSpec {
    ec_per_blk: usize,
    g1_blocks: usize,
    g1_data_cw: usize,
    align_coords: [usize; 2],
    align_count: usize,
}

const QR_VER_M: [QrVerSpec; 7] = [
    QrVerSpec { ec_per_blk: 0,  g1_blocks: 0, g1_data_cw: 0,  align_coords: [0, 0],  align_count: 0 },
    QrVerSpec { ec_per_blk: 10, g1_blocks: 1, g1_data_cw: 16, align_coords: [0, 0],  align_count: 0 },
    QrVerSpec { ec_per_blk: 16, g1_blocks: 1, g1_data_cw: 28, align_coords: [6, 18], align_count: 2 },
    QrVerSpec { ec_per_blk: 26, g1_blocks: 1, g1_data_cw: 44, align_coords: [6, 22], align_count: 2 },
    QrVerSpec { ec_per_blk: 18, g1_blocks: 2, g1_data_cw: 32, align_coords: [6, 26], align_count: 2 },
    QrVerSpec { ec_per_blk: 24, g1_blocks: 2, g1_data_cw: 43, align_coords: [6, 30], align_count: 2 },
    QrVerSpec { ec_per_blk: 16, g1_blocks: 4, g1_data_cw: 27, align_coords: [6, 34], align_count: 2 },
];

const QR_VER_L: [QrVerSpec; 7] = [
    QrVerSpec { ec_per_blk: 0,  g1_blocks: 0, g1_data_cw: 0,   align_coords: [0, 0],  align_count: 0 },
    QrVerSpec { ec_per_blk: 7,  g1_blocks: 1, g1_data_cw: 19,  align_coords: [0, 0],  align_count: 0 },
    QrVerSpec { ec_per_blk: 10, g1_blocks: 1, g1_data_cw: 34,  align_coords: [6, 18], align_count: 2 },
    QrVerSpec { ec_per_blk: 15, g1_blocks: 1, g1_data_cw: 55,  align_coords: [6, 22], align_count: 2 },
    QrVerSpec { ec_per_blk: 20, g1_blocks: 1, g1_data_cw: 80,  align_coords: [6, 26], align_count: 2 },
    QrVerSpec { ec_per_blk: 26, g1_blocks: 1, g1_data_cw: 108, align_coords: [6, 30], align_count: 2 },
    QrVerSpec { ec_per_blk: 18, g1_blocks: 2, g1_data_cw: 68,  align_coords: [6, 34], align_count: 2 },
];

struct GfTables {
    exp: [u8; 512],
    log: [u8; 256],
}

const fn build_gf_tables() -> GfTables {
    let mut exp = [0u8; 512];
    let mut log = [0u8; 256];
    let mut x: u16 = 1;
    let mut i = 0;
    while i < 255 {
        exp[i] = x as u8;
        log[x as usize] = i as u8;
        x <<= 1;
        if (x & 0x100) != 0 {
            x ^= 0x11D;
        }
        i += 1;
    }
    let mut i = 255;
    while i < 512 {
        exp[i] = exp[i - 255];
        i += 1;
    }
    GfTables { exp, log }
}

static GF: GfTables = build_gf_tables();

fn gf_mul(a: u8, b: u8) -> u8 {
    if a == 0 || b == 0 {
        return 0;
    }
    GF.exp[GF.log[a as usize] as usize + GF.log[b as usize] as usize]
}

fn rs_encode(data: &[u8], ec_len: usize, out_ec: &mut [u8]) {
    let mut gen = [0u8; 32];
    gen[0] = 1;
    let mut gen_len = 1usize;
    for i in 0..ec_len {
        let root = GF.exp[i];
        let mut nxt = [0u8; 32];
        for j in 0..gen_len {
            nxt[j] ^= gen[j];
            nxt[j + 1] ^= gf_mul(gen[j], root);
        }
        gen[..=gen_len].copy_from_slice(&nxt[..=gen_len]);
        gen_len += 1;
    }

    let mut buf = [0u8; 160];
    buf[..data.len()].copy_from_slice(data);
    for i in 0..data.len() {
        let coef = buf[i];
        if coef != 0 {
            for j in 1..gen_len {
                buf[i + j] ^= gf_mul(gen[j], coef);
            }
        }
    }
    out_ec[..ec_len].copy_from_slice(&buf[data.len()..data.len() + ec_len]);
}

fn bch_format(ec_bits: u32, mask_id: u32) -> u32 {
    let data = (ec_bits << 3) | mask_id;
    let mut rem = data << 10;
    for s in (0..=4).rev() {
        if (rem & (1u32 << (s + 10))) != 0 {
            rem ^= 0x537u32 << s;
        }
    }
    ((data << 10) | rem) ^ 0x5412u32
}

fn mask_cond(mask_id: usize, r: usize, c: usize) -> bool {
    match mask_id {
        0 => (r + c) % 2 == 0,
        1 => r % 2 == 0,
        2 => c % 3 == 0,
        3 => (r + c) % 3 == 0,
        4 => ((r / 2) + (c / 3)) % 2 == 0,
        5 => ((r * c) % 2) + ((r * c) % 3) == 0,
        6 => (((r * c) % 2) + ((r * c) % 3)) % 2 == 0,
        _ => (((r + c) % 2) + ((r * c) % 3)) % 2 == 0,
    }
}

fn penalty_score(mat: &[[u8; QR_MAX_SIZE]; QR_MAX_SIZE], size: usize) -> i32 {
    let mut score = 0i32;
    for r in 0..size {
        let mut run = 1i32;
        for c in 1..size {
            if mat[r][c] == mat[r][c - 1] {
                run += 1;
            } else {
                if run >= 5 {
                    score += 3 + (run - 5);
                }
                run = 1;
            }
        }
        if run >= 5 {
            score += 3 + (run - 5);
        }
    }
    for c in 0..size {
        let mut run = 1i32;
        for r in 1..size {
            if mat[r][c] == mat[r - 1][c] {
                run += 1;
            } else {
                if run >= 5 {
                    score += 3 + (run - 5);
                }
                run = 1;
            }
        }
        if run >= 5 {
            score += 3 + (run - 5);
        }
    }
    for r in 0..size - 1 {
        for c in 0..size - 1 {
            let v = mat[r][c];
            if v == mat[r][c + 1] && v == mat[r + 1][c] && v == mat[r + 1][c + 1] {
                score += 3;
            }
        }
    }
    const P1: [u8; 11] = [1, 0, 1, 1, 1, 0, 1, 0, 0, 0, 0];
    const P2: [u8; 11] = [0, 0, 0, 0, 1, 0, 1, 1, 1, 0, 1];
    for r in 0..size {
        for c in 0..=size - 11 {
            if mat[r][c..c + 11] == P1 || mat[r][c..c + 11] == P2 {
                score += 40;
            }
        }
    }
    for c in 0..size {
        for r in 0..=size - 11 {
            let mut m1 = true;
            let mut m2 = true;
            for k in 0..11 {
                if mat[r + k][c] != P1[k] {
                    m1 = false;
                }
                if mat[r + k][c] != P2[k] {
                    m2 = false;
                }
            }
            if m1 || m2 {
                score += 40;
            }
        }
    }
    let mut dark = 0i32;
    for r in 0..size {
        for c in 0..size {
            dark += mat[r][c] as i32;
        }
    }
    let pct = (dark * 100) / (size * size) as i32;
    let prev5 = ((pct - (pct % 5)) - 50).abs() / 5;
    let next5 = ((pct + (5 - (pct % 5))) - 50).abs() / 5;
    score += prev5.min(next5) * 10;
    score
}

pub struct QrCode {
    pub size: usize,
    pub grid: [[u8; QR_MAX_SIZE]; QR_MAX_SIZE],
}

pub fn encode_qr(text: &str) -> Option<QrCode> {
    encode_qr_level(text, false)
}

pub fn encode_qr_level(text: &str, ec_level_l: bool) -> Option<QrCode> {
    let table = if ec_level_l { &QR_VER_L } else { &QR_VER_M };
    let ec_bits = if ec_level_l { 1u32 } else { 0u32 };
    let bytes = text.as_bytes();
    let len = bytes.len();
    let ver = (1..=6).find(|&v| {
        let data_cw = table[v].g1_blocks * table[v].g1_data_cw;
        4 + 8 + len * 8 <= data_cw * 8
    })?;

    let spec = &table[ver];
    let total_data_cw = spec.g1_blocks * spec.g1_data_cw;
    let size = ver * 4 + 17;

    let mut bits = Vec::with_capacity(total_data_cw * 8);
    for s in (0..4).rev() {
        bits.push(((0x4u8 >> s) & 1) as u8);
    }
    for s in (0..8).rev() {
        bits.push(((len >> s) & 1) as u8);
    }
    for &b in bytes {
        for s in (0..8).rev() {
            bits.push((b >> s) & 1);
        }
    }
    let rem = total_data_cw * 8 - bits.len();
    for _ in 0..rem.min(4) {
        bits.push(0);
    }
    while bits.len() % 8 != 0 {
        bits.push(0);
    }

    let mut data_cws = Vec::with_capacity(total_data_cw);
    for chunk in bits.chunks_exact(8) {
        let mut v = 0u8;
        for &b in chunk {
            v = (v << 1) | b;
        }
        data_cws.push(v);
    }
    let pad = [0xECu8, 0x11u8];
    let mut pi = 0usize;
    while data_cws.len() < total_data_cw {
        data_cws.push(pad[pi]);
        pi ^= 1;
    }

    let mut data_blks = [[0u8; 128]; 4];
    let mut ec_blks = [[0u8; 32]; 4];
    let mut pos = 0usize;
    for b in 0..spec.g1_blocks {
        data_blks[b][..spec.g1_data_cw].copy_from_slice(&data_cws[pos..pos + spec.g1_data_cw]);
        pos += spec.g1_data_cw;
        rs_encode(&data_blks[b][..spec.g1_data_cw], spec.ec_per_blk, &mut ec_blks[b]);
    }

    let mut stream = Vec::with_capacity(200);
    for i in 0..spec.g1_data_cw {
        for b in 0..spec.g1_blocks {
            stream.push(data_blks[b][i]);
        }
    }
    for i in 0..spec.ec_per_blk {
        for b in 0..spec.g1_blocks {
            stream.push(ec_blks[b][i]);
        }
    }

    let mut base = [[0u8; QR_MAX_SIZE]; QR_MAX_SIZE];
    let mut func = [[0u8; QR_MAX_SIZE]; QR_MAX_SIZE];

    for fi in 0..3 {
        let top: isize = if fi == 2 { (size - 7) as isize } else { 0 };
        let left: isize = if fi == 1 { (size - 7) as isize } else { 0 };
        for dr in -1isize..=7 {
            for dc in -1isize..=7 {
                let rr = top + dr;
                let cc = left + dc;
                if rr >= 0 && rr < size as isize && cc >= 0 && cc < size as isize {
                    let mut val = 0u8;
                    if dr != -1 && dr != 7 && dc != -1 && dc != 7 {
                        if dr == 0 || dr == 6 || dc == 0 || dc == 6 || ((2..=4).contains(&dr) && (2..=4).contains(&dc)) {
                            val = 1;
                        }
                    }
                    base[rr as usize][cc as usize] = val;
                    func[rr as usize][cc as usize] = 1;
                }
            }
        }
    }

    for i in 0..spec.align_count {
        for j in 0..spec.align_count {
            let ar = spec.align_coords[i] as isize;
            let ac = spec.align_coords[j] as isize;
            if func[ar as usize][ac as usize] != 0 {
                continue;
            }
            for dr in -2isize..=2 {
                for dc in -2isize..=2 {
                    let val = if dr.abs() == 2 || dc.abs() == 2 || (dr == 0 && dc == 0) { 1 } else { 0 };
                    base[(ar + dr) as usize][(ac + dc) as usize] = val;
                    func[(ar + dr) as usize][(ac + dc) as usize] = 1;
                }
            }
        }
    }

    for i in 8..size - 8 {
        let bit = if i % 2 == 0 { 1u8 } else { 0u8 };
        if func[6][i] == 0 {
            base[6][i] = bit;
            func[6][i] = 1;
        }
        if func[i][6] == 0 {
            base[i][6] = bit;
            func[i][6] = 1;
        }
    }

    base[size - 8][8] = 1;
    func[size - 8][8] = 1;
    for i in 0..9 {
        func[8][i] = 1;
        func[i][8] = 1;
    }
    for i in 0..8 {
        func[8][size - 1 - i] = 1;
    }
    for i in 0..7 {
        func[size - 1 - i][8] = 1;
    }

    let mut bitstream = Vec::with_capacity(stream.len() * 8);
    for &b in &stream {
        for s in (0..8).rev() {
            bitstream.push((b >> s) & 1);
        }
    }

    let mut bidx = 0usize;
    let mut col: isize = (size - 1) as isize;
    let mut upward = true;
    while col > 0 {
        if col == 6 {
            col -= 1;
        }
        for step in 0..size {
            let r = if upward { size - 1 - step } else { step };
            for k in 0..2 {
                let c = (col - k) as usize;
                if func[r][c] == 0 {
                    base[r][c] = if bidx < bitstream.len() {
                        let v = bitstream[bidx];
                        bidx += 1;
                        v
                    } else {
                        0
                    };
                }
            }
        }
        upward = !upward;
        col -= 2;
    }

    let mut best_score = i32::MAX;
    let mut best_grid = [[0u8; QR_MAX_SIZE]; QR_MAX_SIZE];
    for mask in 0..8usize {
        let mut cand = base;
        for r in 0..size {
            for c in 0..size {
                if func[r][c] == 0 && mask_cond(mask, r, c) {
                    cand[r][c] ^= 1;
                }
            }
        }
        let fmt = bch_format(ec_bits, mask as u32);
        for i in 0..15 {
            let bit = ((fmt >> i) & 1) as u8;
            if i < 6 {
                cand[i][8] = bit;
            } else if i == 6 {
                cand[7][8] = bit;
            } else if i == 7 {
                cand[8][8] = bit;
            } else if i == 8 {
                cand[8][7] = bit;
            } else {
                cand[8][14 - i] = bit;
            }

            if i < 8 {
                cand[8][size - 1 - i] = bit;
            } else {
                cand[size - 15 + i][8] = bit;
            }
        }
        let sc = penalty_score(&cand, size);
        if sc < best_score {
            best_score = sc;
            best_grid = cand;
        }
    }

    Some(QrCode { size, grid: best_grid })
}

pub fn qr_to_svg(text: &str) -> String {
    let Some(qr) = encode_qr(text) else {
        return String::from("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 100 100\"></svg>");
    };
    let quiet = 4usize;
    let total = qr.size + quiet * 2;
    let mut svg = String::with_capacity(4096);
    let _ = write!(
        svg,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {t} {t}\" shape-rendering=\"crispEdges\">\
         <rect width=\"{t}\" height=\"{t}\" fill=\"#ffffff\"/><path fill=\"#14223a\" d=\"",
        t = total
    );
    for r in 0..qr.size {
        for c in 0..qr.size {
            if qr.grid[r][c] != 0 {
                let _ = write!(svg, "M{},{}h1v1h-1z", c + quiet, r + quiet);
            }
        }
    }
    svg.push_str("\"/></svg>");
    svg
}

/// Renders an inverted half-block QR matrix suitable for dark-background Windows consoles:
/// light pixels (white quiet zone + light QR modules) draw white foreground `'█'`/`'▀'`/`'▄'`,
/// while dark QR modules leave the dark console background (`' '`).
pub fn qr_to_console_text(text: &str) -> String {
    let compact_url = text.trim_end_matches('/');
    let Some(qr) = encode_qr_level(compact_url, true) else {
        return String::new();
    };
    let quiet = 1usize;
    let total = qr.size + quiet * 2;
    let is_light = |r: usize, c: usize| -> bool {
        if r < quiet || c < quiet || r >= quiet + qr.size || c >= quiet + qr.size {
            true
        } else {
            qr.grid[r - quiet][c - quiet] == 0
        }
    };

    let mut out = String::with_capacity((total + 4) * ((total + 1) / 2));
    let mut r = 0usize;
    while r < total {
        out.push_str("  ");
        for c in 0..total {
            let top = is_light(r, c);
            let bot = if r + 1 < total { is_light(r + 1, c) } else { true };
            let ch = match (top, bot) {
                (true, true) => '\u{2588}',   // █
                (true, false) => '\u{2580}',  // ▀
                (false, true) => '\u{2584}',  // ▄
                (false, false) => ' ',
            };
            out.push(ch);
        }
        out.push_str("\r\n");
        r += 2;
    }
    out
}

pub fn qr_to_ansi_lines(text: &str) -> Vec<String> {
    let compact_url = text.trim_end_matches('/');
    let Some(qr) = encode_qr_level(compact_url, true) else {
        return Vec::new();
    };
    let quiet = 1usize;
    let total = qr.size + quiet * 2;
    let mut lines = Vec::with_capacity(total);
    for r in 0..total {
        let mut line = String::with_capacity(total * 10 + 16);
        line.push_str("  ");
        for c in 0..total {
            let dark = r >= quiet
                && c >= quiet
                && r < quiet + qr.size
                && c < quiet + qr.size
                && qr.grid[r - quiet][c - quiet] != 0;
            if dark {
                line.push_str("\x1b[40m  ");
            } else {
                line.push_str("\x1b[107m  ");
            }
        }
        line.push_str("\x1b[0m\n");
        lines.push(line);
    }
    lines
}

pub fn emit_debug_str(s: &str) {
    let mut buf = Vec::with_capacity(s.len() + 1);
    for &b in s.as_bytes() {
        buf.push(if b == 0 { b' ' } else { b });
    }
    buf.push(0);
    unsafe { crate::win32::OutputDebugStringA(buf.as_ptr()) };
}

pub fn print_console_qr(url: &str, song_count: usize) {
    let compact_url = url.trim_end_matches('/');
    let qr_txt = qr_to_console_text(compact_url);
    let mut msg = String::with_capacity(qr_txt.len() + 128);
    let _ = writeln!(msg, "[ChuniPicker] {} ({} 首)\r", compact_url, song_count);
    msg.push_str(&qr_txt);

    let dbg_summary = format!("[ChuniPicker] Ready: {} ({} songs)\n", compact_url, song_count);

    unsafe {
        let mut wrote = false;
        let h = crate::win32::GetStdHandle(crate::win32::STD_OUTPUT_HANDLE);
        if !h.is_null() && h as isize != -1 {
            let mut mode: u32 = 0;
            let mut written: u32 = 0;
            if crate::win32::GetConsoleMode(h, &mut mode) != 0 {
                let wide: Vec<u16> = msg.encode_utf16().collect();
                wrote = crate::win32::WriteConsoleW(
                    h,
                    wide.as_ptr(),
                    wide.len() as u32,
                    &mut written,
                    core::ptr::null_mut(),
                ) != 0;
            } else {
                let ftype = crate::win32::GetFileType(h);
                if ftype == crate::win32::FILE_TYPE_PIPE || ftype == crate::win32::FILE_TYPE_DISK {
                    let bytes = msg.as_bytes();
                    wrote = crate::win32::WriteFile(
                        h,
                        bytes.as_ptr(),
                        bytes.len() as u32,
                        &mut written,
                        core::ptr::null_mut(),
                    ) != 0;
                }
            }
        }

        emit_debug_str(&dbg_summary);
        if !wrote {
            for line in qr_to_ansi_lines(compact_url) {
                emit_debug_str(&line);
            }
        }
    }
}

use miniz_oxide::deflate::compress_to_vec_zlib;

pub fn try_vec_zeroed(len: usize) -> Option<Vec<u8>> {
    let mut v = Vec::new();
    if v.try_reserve_exact(len).is_err() {
        return None;
    }
    v.resize(len, 0);
    Some(v)
}

const fn make_crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut n = 0usize;
    while n < 256 {
        let mut c = n as u32;
        let mut k = 0;
        while k < 8 {
            if (c & 1) != 0 {
                c = 0xEDB8_8320u32 ^ (c >> 1);
            } else {
                c >>= 1;
            }
            k += 1;
        }
        table[n] = c;
        n += 1;
    }
    table
}

static CRC_TABLE: [u32; 256] = make_crc_table();

fn crc32(parts: &[&[u8]]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for part in parts {
        for &b in *part {
            c = CRC_TABLE[((c ^ b as u32) & 0xFF) as usize] ^ (c >> 8);
        }
    }
    !c
}

fn push_chunk(out: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(tag);
    out.extend_from_slice(data);
    let c = crc32(&[tag, data]);
    out.extend_from_slice(&c.to_be_bytes());
}

/// Encodes an RGBA8 image into a zlib-compressed PNG using PNG Sub (type 1) scanline filtering.
pub fn encode_rgba(w: u32, h: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    if w == 0 || h == 0 || w > 4096 || h > 4096 {
        return None;
    }
    let stride = (w as usize).checked_mul(4)?;
    let need = stride.checked_mul(h as usize)?;
    if rgba.len() < need {
        return None;
    }

    let filt_len = stride.checked_add(1)?.checked_mul(h as usize)?;
    let mut filtered = Vec::new();
    if filtered.try_reserve_exact(filt_len).is_err() {
        return None;
    }
    for y in 0..h as usize {
        let row = &rgba[y * stride..(y + 1) * stride];
        filtered.push(1); // PNG filter type 1: Sub
        for x in 0..stride {
            let left = if x >= 4 { row[x - 4] } else { 0 };
            filtered.push(row[x].wrapping_sub(left));
        }
    }

    let idat = compress_to_vec_zlib(&filtered, 1);
    drop(filtered);

    let mut out = Vec::new();
    if out.try_reserve_exact(64 + idat.len()).is_err() {
        return None;
    }
    out.extend_from_slice(b"\x89PNG\r\n\x1a\n");

    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&w.to_be_bytes());
    ihdr[4..8].copy_from_slice(&h.to_be_bytes());
    ihdr[8] = 8; // bit depth
    ihdr[9] = 6; // color type: RGBA
    ihdr[10] = 0;
    ihdr[11] = 0;
    ihdr[12] = 0;
    push_chunk(&mut out, b"IHDR", &ihdr);
    push_chunk(&mut out, b"IDAT", &idat);
    push_chunk(&mut out, b"IEND", &[]);
    Some(out)
}

/// Encodes an RGBA image into a 150x150 (or proportional 24-bit bottom-up BMP).
pub fn encode_bmp24_resized_150(w: u32, h: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    if w == 0 || h == 0 || rgba.len() < (w as usize) * (h as usize) * 4 {
        return None;
    }
    let dw = if w >= 2 { 150u32 } else { w };
    let dh = if h >= 2 { 150u32 } else { h };
    let row_stride = ((dw * 3 + 3) & !3) as usize;
    let img_sz = row_stride * (dh as usize);
    let total_sz = 54 + img_sz;

    let mut bmp = try_vec_zeroed(total_sz)?;
    bmp[0] = b'B';
    bmp[1] = b'M';
    bmp[2..6].copy_from_slice(&(total_sz as u32).to_le_bytes());
    bmp[10..14].copy_from_slice(&54u32.to_le_bytes());
    bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
    bmp[18..22].copy_from_slice(&(dw as i32).to_le_bytes());
    bmp[22..26].copy_from_slice(&(dh as i32).to_le_bytes());
    bmp[26..28].copy_from_slice(&1u16.to_le_bytes());
    bmp[28..30].copy_from_slice(&24u16.to_le_bytes());
    bmp[34..38].copy_from_slice(&(img_sz as u32).to_le_bytes());

    let pix = &mut bmp[54..];
    for dy in 0..dh {
        let y0 = (dy * h) / dh;
        let mut y1 = ((dy + 1) * h) / dh;
        if y1 <= y0 {
            y1 = (y0 + 1).min(h);
        }
        let dst_row = &mut pix[(dh - 1 - dy) as usize * row_stride..][..row_stride];
        for dx in 0..dw {
            let x0 = (dx * w) / dw;
            let mut x1 = ((dx + 1) * w) / dw;
            if x1 <= x0 {
                x1 = (x0 + 1).min(w);
            }
            let (mut sr, mut sg, mut sb, mut cnt) = (0u32, 0u32, 0u32, 0u32);
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let s = ((sy * w + sx) as usize) * 4;
                    sr += rgba[s] as u32;
                    sg += rgba[s + 1] as u32;
                    sb += rgba[s + 2] as u32;
                    cnt += 1;
                }
            }
            let di = (dx as usize) * 3;
            dst_row[di] = (sb / cnt) as u8;
            dst_row[di + 1] = (sg / cnt) as u8;
            dst_row[di + 2] = (sr / cnt) as u8;
        }
    }
    Some(bmp)
}

use crate::png::{encode_bmp24_resized_150, encode_rgba, try_vec_zeroed};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

fn rd_u16(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}

fn rd_u32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

fn rgb565(c: u16) -> [u8; 3] {
    let r = ((c >> 11) & 0x1F) as u32;
    let g = ((c >> 5) & 0x3F) as u32;
    let b = (c & 0x1F) as u32;
    [
        ((r * 255 + 15) / 31) as u8,
        ((g * 255 + 31) / 63) as u8,
        ((b * 255 + 15) / 31) as u8,
    ]
}

fn extract_mask(pix: u32, mask: u32) -> u8 {
    if mask == 0 {
        return 0;
    }
    let shift = mask.trailing_zeros();
    let maxv = (mask >> shift) as u64;
    let val = ((pix & mask) >> shift) as u64;
    ((val * 255 + (maxv / 2)) / maxv) as u8
}

fn decode_bc1_colors(blk: &[u8], force_4color: bool, transparent_alpha: bool) -> [[u8; 4]; 16] {
    let c0 = rd_u16(blk, 0);
    let c1 = rd_u16(blk, 2);
    let lut = rd_u32(blk, 4);

    let p0 = rgb565(c0);
    let p1 = rgb565(c1);
    let mut pal = [[0u8; 4]; 4];
    pal[0] = [p0[0], p0[1], p0[2], 255];
    pal[1] = [p1[0], p1[1], p1[2], 255];

    if force_4color || c0 > c1 {
        for ch in 0..3 {
            pal[2][ch] = ((2 * p0[ch] as u16 + p1[ch] as u16 + 1) / 3) as u8;
            pal[3][ch] = ((p0[ch] as u16 + 2 * p1[ch] as u16 + 1) / 3) as u8;
        }
        pal[2][3] = 255;
        pal[3][3] = 255;
    } else {
        for ch in 0..3 {
            pal[2][ch] = ((p0[ch] as u16 + p1[ch] as u16) / 2) as u8;
            pal[3][ch] = 0;
        }
        pal[2][3] = 255;
        pal[3][3] = if transparent_alpha { 0 } else { 255 };
    }

    let mut out = [[0u8; 4]; 16];
    for i in 0..16 {
        let idx = ((lut >> (i * 2)) & 3) as usize;
        out[i] = pal[idx];
    }
    out
}

fn decode_bc3_alpha(blk: &[u8]) -> [u8; 16] {
    let a0 = blk[0];
    let a1 = blk[1];
    let mut pal = [0u8; 8];
    pal[0] = a0;
    pal[1] = a1;
    if a0 > a1 {
        for i in 1..=6 {
            pal[i + 1] = (((7 - i) as u16 * a0 as u16 + i as u16 * a1 as u16 + 3) / 7) as u8;
        }
    } else {
        for i in 1..=4 {
            pal[i + 1] = (((5 - i) as u16 * a0 as u16 + i as u16 * a1 as u16 + 2) / 5) as u8;
        }
        pal[6] = 0;
        pal[7] = 255;
    }

    let bits: u64 = (blk[2] as u64)
        | ((blk[3] as u64) << 8)
        | ((blk[4] as u64) << 16)
        | ((blk[5] as u64) << 24)
        | ((blk[6] as u64) << 32)
        | ((blk[7] as u64) << 40);

    let mut out = [255u8; 16];
    for i in 0..16 {
        let idx = ((bits >> (i * 3)) & 7) as usize;
        out[i] = pal[idx];
    }
    out
}

#[derive(Copy, Clone)]
enum DdsKind {
    Bc1,
    Bc2,
    Bc3,
    Rgb(usize),
}

struct DdsHeader {
    w: u32,
    h: u32,
    data_off: u64,
    rmask: u32,
    gmask: u32,
    bmask: u32,
    amask: u32,
    kind: DdsKind,
}

fn parse_dds_header(f: &mut File) -> Option<DdsHeader> {
    let file_len = f.metadata().ok()?.len();
    if file_len < 128 || file_len > 32 * 1024 * 1024 {
        return None;
    }
    let mut hdr = [0u8; 128];
    f.read_exact(&mut hdr).ok()?;
    if &hdr[0..4] != b"DDS " || rd_u32(&hdr, 4) != 124 {
        return None;
    }
    let h = rd_u32(&hdr, 12);
    let w = rd_u32(&hdr, 16);
    if w == 0 || h == 0 || w > 4096 || h > 4096 {
        return None;
    }

    let pf_flags = rd_u32(&hdr, 80);
    let fourcc = rd_u32(&hdr, 84);
    let rgb_bits = rd_u32(&hdr, 88);
    let rmask = rd_u32(&hdr, 92);
    let gmask = rd_u32(&hdr, 96);
    let bmask = rd_u32(&hdr, 100);
    let amask = rd_u32(&hdr, 104);

    let mut data_off = 128u64;
    if (pf_flags & 0x4) != 0 && fourcc == u32::from_le_bytes(*b"DX10") {
        data_off += 20;
    }
    if data_off >= file_len {
        return None;
    }

    let kind = if (pf_flags & 0x4) != 0 {
        match &fourcc.to_le_bytes() {
            b"DXT1" => DdsKind::Bc1,
            b"DXT3" => DdsKind::Bc2,
            b"DXT5" => DdsKind::Bc3,
            _ => return None,
        }
    } else if (pf_flags & 0x40) != 0 && matches!(rgb_bits, 16 | 24 | 32) {
        DdsKind::Rgb((rgb_bits / 8) as usize)
    } else {
        return None;
    };

    let avail = file_len - data_off;
    let needed = match kind {
        DdsKind::Bc1 => ((w + 3) / 4) as u64 * ((h + 3) / 4) as u64 * 8,
        DdsKind::Bc2 | DdsKind::Bc3 => ((w + 3) / 4) as u64 * ((h + 3) / 4) as u64 * 16,
        DdsKind::Rgb(bpp) => w as u64 * h as u64 * bpp as u64,
    };
    if avail < needed {
        return None;
    }

    Some(DdsHeader { w, h, data_off, rmask, gmask, bmask, amask, kind })
}

/// Decodes an optional crop region with optional 2x box downscaling without ever allocating
/// a full-resolution intermediate buffer for large textures (e.g. 2048x2352 select boxes).
pub fn decode_dds_region_rgba(
    path: &Path,
    crop: Option<(u32, u32, u32, u32)>,
    downscale2x: bool,
) -> Option<(u32, u32, Vec<u8>)> {
    let mut f = File::open(path).ok()?;
    let info = parse_dds_header(&mut f)?;
    decode_dds_region_rgba_from_file(&mut f, &info, crop, downscale2x)
}

fn decode_dds_region_rgba_from_file(
    f: &mut File,
    info: &DdsHeader,
    crop: Option<(u32, u32, u32, u32)>,
    downscale2x: bool,
) -> Option<(u32, u32, Vec<u8>)> {

    let (rx0, ry0, rw, rh) = match crop {
        Some((x, y, cw, ch)) => {
            let x0 = x.min(info.w);
            let y0 = y.min(info.h);
            let x1 = x0.saturating_add(cw).min(info.w);
            let y1 = y0.saturating_add(ch).min(info.h);
            (x0, y0, x1 - x0, y1 - y0)
        }
        None => (0, 0, info.w, info.h),
    };
    if rw == 0 || rh == 0 {
        return None;
    }

    let out_w = if downscale2x { (rw / 2).max(1) } else { rw };
    let out_h = if downscale2x { (rh / 2).max(1) } else { rh };
    let out_stride = (out_w as usize).checked_mul(4)?;
    let mut out = try_vec_zeroed(out_stride.checked_mul(out_h as usize)?)?;

    let row_bytes = (rw as usize) * 4;
    let mut even_row = if downscale2x { try_vec_zeroed(row_bytes)? } else { Vec::new() };
    let mut cur_row = try_vec_zeroed(row_bytes)?;
    let mut has_even = false;

    let mut feed_crop_row = |cy: u32, row_data: &[u8]| {
        if !downscale2x {
            let dst_off = (cy as usize) * out_stride;
            out[dst_off..dst_off + row_bytes].copy_from_slice(row_data);
        } else if rh == 1 && cy == 0 {
            let dst = &mut out[..out_stride];
            for dx in 0..out_w as usize {
                let s0 = dx * 8;
                let s1 = if s0 + 4 < row_bytes { s0 + 4 } else { s0 };
                let d = dx * 4;
                for ch in 0..4 {
                    let sum = row_data[s0 + ch] as u32 + row_data[s1 + ch] as u32 + 1;
                    dst[d + ch] = (sum >> 1) as u8;
                }
            }
        } else if cy % 2 == 0 {
            even_row.copy_from_slice(row_data);
            has_even = true;
        } else if has_even {
            let dy = cy / 2;
            if dy < out_h {
                let dst = &mut out[(dy as usize) * out_stride..][..out_stride];
                for dx in 0..out_w as usize {
                    let s0 = dx * 8;
                    let s1 = if s0 + 4 < row_bytes { s0 + 4 } else { s0 };
                    let d = dx * 4;
                    for ch in 0..4 {
                        let sum = even_row[s0 + ch] as u32
                            + even_row[s1 + ch] as u32
                            + row_data[s0 + ch] as u32
                            + row_data[s1 + ch] as u32
                            + 2;
                        dst[d + ch] = (sum >> 2) as u8;
                    }
                }
            }
            has_even = false;
        }
    };

    match info.kind {
        DdsKind::Bc1 | DdsKind::Bc2 | DdsKind::Bc3 => {
            let is_bc1 = matches!(info.kind, DdsKind::Bc1);
            let is_bc2 = matches!(info.kind, DdsKind::Bc2);
            let blk_stride = if is_bc1 { 8usize } else { 16usize };
            let bw_total = ((info.w + 3) / 4) as u64;

            let bx0 = rx0 / 4;
            let bx1 = (rx0 + rw + 3) / 4;
            let by0 = ry0 / 4;
            let by1 = (ry0 + rh + 3) / 4;
            let span_blocks = (bx1 - bx0) as usize;
            let mut blk_row_buf = try_vec_zeroed(span_blocks * blk_stride)?;
            let mut strip = try_vec_zeroed(row_bytes * 4)?;

            for by in by0..by1 {
                let seek_off =
                    info.data_off + (by as u64 * bw_total + bx0 as u64) * blk_stride as u64;
                f.seek(SeekFrom::Start(seek_off)).ok()?;
                f.read_exact(&mut blk_row_buf).ok()?;

                for bi in 0..span_blocks {
                    let bx = bx0 + bi as u32;
                    let blk = &blk_row_buf[bi * blk_stride..];
                    let (alphas, c_blk) = if is_bc1 {
                        ([255u8; 16], &blk[0..8])
                    } else if is_bc2 {
                        let mut a = [255u8; 16];
                        for i in 0..8 {
                            let byte = blk[i];
                            a[i * 2] = (byte & 0x0F) * 17;
                            a[i * 2 + 1] = ((byte >> 4) & 0x0F) * 17;
                        }
                        (a, &blk[8..16])
                    } else {
                        (decode_bc3_alpha(blk), &blk[8..16])
                    };

                    let px = decode_bc1_colors(c_blk, !is_bc1, is_bc1);
                    for py in 0..4u32 {
                        let sy = by * 4 + py;
                        if sy < ry0 || sy >= ry0 + rh {
                            continue;
                        }
                        let dst_row = &mut strip[(py as usize) * row_bytes..];
                        for px_i in 0..4u32 {
                            let sx = bx * 4 + px_i;
                            if sx < rx0 || sx >= rx0 + rw {
                                continue;
                            }
                            let idx = (py * 4 + px_i) as usize;
                            let d = ((sx - rx0) as usize) * 4;
                            dst_row[d] = px[idx][0];
                            dst_row[d + 1] = px[idx][1];
                            dst_row[d + 2] = px[idx][2];
                            dst_row[d + 3] = if is_bc1 { px[idx][3] } else { alphas[idx] };
                        }
                    }
                }

                for py in 0..4u32 {
                    let sy = by * 4 + py;
                    if sy >= ry0 && sy < ry0 + rh {
                        let s_off = (py as usize) * row_bytes;
                        cur_row.copy_from_slice(&strip[s_off..s_off + row_bytes]);
                        feed_crop_row(sy - ry0, &cur_row);
                    }
                }
            }
        }
        DdsKind::Rgb(bpp) => {
            let src_span_bytes = (rw as usize) * bpp;
            let mut src_row = try_vec_zeroed(src_span_bytes)?;
            for cy in 0..rh {
                let sy = ry0 + cy;
                let seek_off = info.data_off + (sy as u64 * info.w as u64 + rx0 as u64) * bpp as u64;
                f.seek(SeekFrom::Start(seek_off)).ok()?;
                f.read_exact(&mut src_row).ok()?;
                for cx in 0..rw as usize {
                    let off = cx * bpp;
                    let val = match bpp {
                        2 => rd_u16(&src_row, off) as u32,
                        3 => {
                            (src_row[off] as u32)
                                | ((src_row[off + 1] as u32) << 8)
                                | ((src_row[off + 2] as u32) << 16)
                        }
                        _ => rd_u32(&src_row, off),
                    };
                    let d = cx * 4;
                    cur_row[d] = extract_mask(val, info.rmask);
                    cur_row[d + 1] = extract_mask(val, info.gmask);
                    cur_row[d + 2] = extract_mask(val, info.bmask);
                    cur_row[d + 3] = if info.amask != 0 {
                        extract_mask(val, info.amask)
                    } else {
                        255
                    };
                }
                feed_crop_row(cy, &cur_row);
            }
        }
    }

    Some((out_w, out_h, out))
}

pub fn decode_jacket_bmp150(path: &Path) -> Option<Vec<u8>> {
    let mut f = File::open(path).ok()?;
    let info = parse_dds_header(&mut f)?;
    let downscale2x = info.w > 512 || info.h > 512;
    let (w, h, rgba) = decode_dds_region_rgba_from_file(&mut f, &info, None, downscale2x)?;
    encode_bmp24_resized_150(w, h, &rgba)
}

pub fn find_texture_dir(game_dir: &Path) -> Option<PathBuf> {
    let p1 = game_dir.join("..").join("data").join("surfboard").join("texture");
    if p1.is_dir() {
        return Some(p1);
    }
    let p2 = game_dir.join("data").join("surfboard").join("texture");
    if p2.is_dir() {
        return Some(p2);
    }
    None
}

fn find_versions_atlas_path(tex_dir: &Path) -> Option<PathBuf> {
    let preferred = tex_dir.join("CHU_UI_Common_Select_genre_00_v10.dds");
    if preferred.is_file() {
        return Some(preferred);
    }
    if let Ok(entries) = fs::read_dir(tex_dir) {
        let mut best: Option<(u32, PathBuf)> = None;
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let Some(fname) = p.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            let lower = fname.to_ascii_lowercase();
            if let Some(rest) = lower.strip_prefix("chu_ui_common_select_genre_00_v") {
                if let Some(digits) = rest.strip_suffix(".dds") {
                    if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                        if let Ok(ver) = digits.parse::<u32>() {
                            if best.as_ref().is_none_or(|(bver, _)| ver > *bver) {
                                best = Some((ver, p));
                            }
                        }
                    }
                }
            }
        }
        if let Some((_, p)) = best {
            return Some(p);
        }
    }
    let xvx_fallback = tex_dir.join("CHU_UI_Select_genre_version_00.dds");
    if xvx_fallback.is_file() {
        return Some(xvx_fallback);
    }
    None
}

pub fn resolve_bg_dds_path(game_dir: &Path, key: &str) -> Option<PathBuf> {
    let filename = match key {
        "bg-mate" => "CHU_UI_Common_BK_00_Mate.dds",
        "bg-cloud" => "CHU_UI_Common_BK_00_Mate_cloud.dds",
        "bg-ribbons" => "CHU_UI_Common_BK_01_Mate.dds",
        "bg-parts" => "CHU_UI_Common_BK_02_Mate_a.dds",
        "bg-windows" => "CHU_UI_Common_BK_03_Mate_a.dds",
        "bg-stripes" => "CHU_UI_MateGarden_count_01.dds",
        "bg-looptext" => "CHU_UI_Common_BK_03_Mate_a_looptext.dds",
        _ => return None,
    };
    let p = find_texture_dir(game_dir)?.join(filename);
    if p.is_file() {
        Some(p)
    } else {
        None
    }
}

pub fn load_version_logo_png(game_dir: &Path, ver_id: i32) -> Option<Vec<u8>> {
    if !(0..22).contains(&ver_id) {
        return None;
    }
    let tex_dir = find_texture_dir(game_dir)?;
    let path = find_versions_atlas_path(&tex_dir)?;
    const VER_COLS_X: [u32; 4] = [5, 210, 409, 615];
    const VER_ROWS_Y: [u32; 6] = [12, 168, 322, 482, 654, 812];
    let crop = if ver_id == 21 {
        (614, 488, 204, 140)
    } else {
        let col = (ver_id as usize) / 6;
        let row = (ver_id as usize) % 6;
        (VER_COLS_X[col], VER_ROWS_Y[row], 202, 146)
    };
    let (w, h, rgba) = decode_dds_region_rgba(&path, Some(crop), false)?;
    encode_rgba(w, h, &rgba)
}

pub fn load_ui_asset_png(game_dir: &Path, key: &str) -> Option<Vec<u8>> {
    let tex_dir = find_texture_dir(game_dir)?;
    let (path, crop, downscale2x) = if key == "versions" {
        (find_versions_atlas_path(&tex_dir)?, None, true)
    } else {
        let (filename, crop, downscale2x) = match key {
            "bg-stripe" => ("CHU_UI_Common_pattern_00.dds", None, false),
            "logo-mate" => ("CHU_UI_Common_Select_genre_00_v10.dds", Some((614, 488, 204, 140)), false),
            "diff-ribbons" => ("CHU_UI_Category_00.dds", None, false),
            "frame-gold" => ("CHU_UI_select_genre_00.dds", Some((2, 162, 318, 74)), false),
            "frame-blue" => ("CHU_UI_select_genre_00.dds", Some((2, 85, 318, 68)), false),
            "card-basic" => ("CHU_UI_Common_select_box_00.dds", Some((7, 5, 427, 412)), true),
            "card-adv" => ("CHU_UI_Common_select_box_00.dds", Some((449, 5, 427, 412)), true),
            "card-exp" => ("CHU_UI_Common_select_box_00.dds", Some((890, 5, 428, 412)), true),
            "card-mas" => ("CHU_UI_Common_select_box_00.dds", Some((1330, 5, 430, 412)), true),
            "card-ult" => ("CHU_UI_Common_select_box_00.dds", Some((7, 593, 427, 412)), true),
            "card-we" => ("CHU_UI_Common_select_box_00.dds", Some((449, 593, 427, 412)), true),
            _ => return None,
        };
        (tex_dir.join(filename), crop, downscale2x)
    };
    let (w, h, rgba) = decode_dds_region_rgba(&path, crop, downscale2x)?;
    encode_rgba(w, h, &rgba)
}

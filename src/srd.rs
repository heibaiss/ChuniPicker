use crate::dds::{find_texture_dir, resolve_bg_dds_path};
use crate::music_db::push_json_str;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone)]
enum VtbfVal {
    U32(u32),
    I32(i32),
    F32(f32),
    Str(String),
    Color([u8; 4]),
    Vec(Vec<VtbfVal>),
}

impl VtbfVal {
    fn as_i32(&self) -> Option<i32> {
        match self {
            VtbfVal::I32(v) => Some(*v),
            VtbfVal::U32(v) => Some(*v as i32),
            VtbfVal::F32(v) => Some(*v as i32),
            _ => None,
        }
    }

    fn as_f32(&self) -> Option<f32> {
        match self {
            VtbfVal::F32(v) => Some(*v),
            VtbfVal::I32(v) => Some(*v as f32),
            VtbfVal::U32(v) => Some(*v as f32),
            _ => None,
        }
    }

    fn as_color(&self) -> Option<[u8; 4]> {
        match self {
            VtbfVal::Color(c) => Some(*c),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            VtbfVal::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    fn as_vec(&self) -> Option<&[VtbfVal]> {
        match self {
            VtbfVal::Vec(v) => Some(v.as_slice()),
            _ => None,
        }
    }
}

struct VtbfRecord {
    fields: Vec<(u8, VtbfVal)>,
}

impl VtbfRecord {
    fn first(&self, fid: u8) -> Option<&VtbfVal> {
        self.fields.iter().find(|(k, _)| *k == fid).map(|(_, v)| v)
    }

    fn all(&self, fid: u8) -> impl Iterator<Item = &VtbfVal> {
        self.fields.iter().filter(move |(k, _)| *k == fid).map(|(_, v)| v)
    }
}

fn rd_u16_le(b: &[u8], off: usize) -> Option<u16> {
    let s = b.get(off..off + 2)?;
    Some(u16::from_le_bytes([s[0], s[1]]))
}

fn rd_i16_le(b: &[u8], off: usize) -> Option<i16> {
    let s = b.get(off..off + 2)?;
    Some(i16::from_le_bytes([s[0], s[1]]))
}

fn rd_u32_le(b: &[u8], off: usize) -> Option<u32> {
    let s = b.get(off..off + 4)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn rd_i32_le(b: &[u8], off: usize) -> Option<i32> {
    let s = b.get(off..off + 4)?;
    Some(i32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn rd_f32_le(b: &[u8], off: usize) -> Option<f32> {
    let s = b.get(off..off + 4)?;
    Some(f32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn read_prim(buf: &[u8], pos: &mut usize, base: u8) -> Option<VtbfVal> {
    match base {
        0x01 | 0x04 => {
            let v = *buf.get(*pos)?;
            *pos += 1;
            Some(VtbfVal::U32(v as u32))
        }
        0x02 => {
            let b0 = *buf.get(*pos)?;
            let slen = if b0 < 0x80 {
                *pos += 1;
                b0 as usize
            } else if b0 == 0x80 {
                let l = *buf.get(*pos + 1)? as usize;
                *pos += 2;
                l
            } else if b0 == 0x81 {
                let l = rd_u16_le(buf, *pos + 1)? as usize;
                *pos += 3;
                l
            } else {
                return None;
            };
            let bytes = buf.get(*pos..*pos + slen)?;
            *pos += slen;
            Some(VtbfVal::Str(String::from_utf8_lossy(bytes).into_owned()))
        }
        0x05 => {
            let v = rd_i16_le(buf, *pos)?;
            *pos += 2;
            Some(VtbfVal::I32(v as i32))
        }
        0x06 => {
            let v = rd_u16_le(buf, *pos)?;
            *pos += 2;
            Some(VtbfVal::U32(v as u32))
        }
        0x08 => {
            let v = rd_i32_le(buf, *pos)?;
            *pos += 4;
            Some(VtbfVal::I32(v))
        }
        0x09 => {
            let v = rd_u32_le(buf, *pos)?;
            *pos += 4;
            Some(VtbfVal::U32(v))
        }
        0x0a => {
            let v = rd_f32_le(buf, *pos)?;
            *pos += 4;
            Some(VtbfVal::F32(v))
        }
        0x0b => {
            let v = rd_u32_le(buf, *pos)?;
            *pos += 4;
            Some(VtbfVal::I32(v as i32))
        }
        0x0c => {
            let s = buf.get(*pos..*pos + 4)?;
            *pos += 4;
            Some(VtbfVal::Color([s[0], s[1], s[2], s[3]]))
        }
        _ => None,
    }
}

fn parse_vtbf_records(body: &[u8]) -> Option<Vec<VtbfRecord>> {
    let mut pos = 8usize;
    let n = body.len();
    let mut records = Vec::new();
    let mut cur = VtbfRecord { fields: Vec::new() };

    while pos < n {
        let fid = body[pos];
        if fid == 0xfc {
            pos += if pos + 1 < n && body[pos + 1] == 0x00 { 2 } else { 1 };
            continue;
        }
        if fid == 0xfe {
            records.push(cur);
            cur = VtbfRecord { fields: Vec::new() };
            pos += if pos + 1 < n && body[pos + 1] == 0x00 { 2 } else { 1 };
            continue;
        }
        if fid == 0xfd {
            if !cur.fields.is_empty() {
                records.push(cur);
                cur = VtbfRecord { fields: Vec::new() };
            }
            pos += if pos + 1 < n && body[pos + 1] == 0x00 { 2 } else { 1 };
            continue;
        }
        if fid == 0xff {
            pos += 1;
            continue;
        }
        if pos + 1 >= n {
            break;
        }
        let tc = body[pos + 1];
        pos += 2;
        let flag = tc & 0xc0;
        let base = tc & 0x3f;

        let val = match flag {
            0x00 => read_prim(body, &mut pos, base)?,
            0x40 => {
                let cnt = (*body.get(pos)? as usize) + 2;
                pos += 1;
                let mut vec = Vec::with_capacity(cnt);
                for _ in 0..cnt {
                    vec.push(read_prim(body, &mut pos, base)?);
                }
                VtbfVal::Vec(vec)
            }
            0x80 => {
                let b0 = *body.get(pos)?;
                let cnt = if b0 == 0x08 {
                    let c = (*body.get(pos + 1)? as usize) + 1;
                    pos += 2;
                    c
                } else if b0 == 0x10 {
                    let c = (rd_u16_le(body, pos + 1)? as usize) + 1;
                    pos += 3;
                    c
                } else {
                    pos += 1;
                    (b0 as usize) + 1
                };
                let mut vec = Vec::with_capacity(cnt);
                for _ in 0..cnt {
                    vec.push(read_prim(body, &mut pos, base)?);
                }
                VtbfVal::Vec(vec)
            }
            _ => return None,
        };
        cur.fields.push((fid, val));
    }

    if !cur.fields.is_empty() {
        records.push(cur);
    }
    Some(records)
}

#[derive(Clone)]
struct TextureInfo {
    key: String,
    w: u32,
    h: u32,
    crops: Vec<[i32; 4]>,
}

struct SliceInfo {
    sw: i32,
    sh: i32,
    tex_idx: i32,
    crop_idx: i32,
    col: [u8; 4],
}

enum CastKind {
    Null,
    Img {
        w: f32,
        h: f32,
        px: f32,
        py: f32,
        tex_idx: i32,
        crop_idx: i32,
        vc: Vec<[u8; 4]>,
    },
    Slice {
        w: f32,
        h: f32,
        px: f32,
        py: f32,
        vc: Option<[u8; 4]>,
        slices: Vec<SliceInfo>,
    },
}

struct TrackInfo {
    tp: i32,
    f0: i32,
    f1: i32,
    frames: Vec<i32>,
    vals: Vec<f32>,
    interps: Vec<i32>,
    in_t: Vec<f32>,
    out_t: Vec<f32>,
}

struct NodeInfo {
    name: String,
    ch: i32,
    sb: i32,
    tx: f32,
    ty: f32,
    rz: i32,
    sx: f32,
    sy: f32,
    col: [u8; 4],
    cast: CastKind,
    tracks: Vec<TrackInfo>,
}

fn map_texture_key(name: &str) -> Option<&'static str> {
    match name {
        "CHU_UI_Common_BK_01_Mate" => Some("bg-ribbons"),
        "CHU_UI_Common_BK_02_Mate_a" => Some("bg-parts"),
        "CHU_UI_Common_BK_03_Mate_a" => Some("bg-windows"),
        "CHU_UI_MateGarden_count_01" => Some("bg-stripes"),
        "CHU_UI_Common_BK_03_Mate_a_looptext" => Some("bg-looptext"),
        "CHU_UI_Common_BK_00_Mate_cloud" => Some("bg-cloud"),
        "CHU_UI_Common_BK_00_Mate" => Some("bg-mate"),
        _ => None,
    }
}

fn extract_pair(v: &VtbfVal) -> Option<(usize, usize)> {
    let s = v.as_vec()?;
    if s.len() < 2 {
        return None;
    }
    let a = s[0].as_i32()?;
    let b = s[1].as_i32()?;
    if a < 0 || b < 0 {
        return None;
    }
    Some((a as usize, b as usize))
}

fn push_clean_f32(out: &mut String, v: f32) {
    if !v.is_finite() {
        out.push('0');
        return;
    }
    let rounded = v.round();
    if (v - rounded).abs() < 1e-4 {
        let _ = write!(out, "{}", rounded as i64);
    } else {
        let mut s = format!("{:.5}", v);
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
        out.push_str(&s);
    }
}

fn push_rgba(out: &mut String, c: [u8; 4]) {
    let _ = write!(out, "[{},{},{},{}]", c[0], c[1], c[2], c[3]);
}

pub struct BgSceneData {
    pub json: Vec<u8>,
    pub dds_allowlist: HashMap<String, PathBuf>,
}

pub fn is_safe_dds_stem(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 96
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn parse_bg_srd_version(filename: &str) -> Option<(u32, u32)> {
    let lower = filename.to_ascii_lowercase();
    if lower == "chu_ui_common_bk_00.srd" {
        return Some((0, 0));
    }
    let stem = lower.strip_prefix("chu_ui_common_bk_00_v")?;
    let digits = stem.strip_suffix(".srd")?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let ver = digits.parse::<u32>().ok()?;
    Some((1, ver))
}

pub fn find_best_bg_srd(game_dir: &Path) -> Option<PathBuf> {
    let dirs = [
        game_dir
            .join("..")
            .join("data")
            .join("surfboard")
            .join("common")
            .join("commonBackGround"),
        game_dir
            .join("data")
            .join("surfboard")
            .join("common")
            .join("commonBackGround"),
    ];
    for dir in dirs {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut best: Option<((u32, u32), PathBuf)> = None;
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let Some(fname) = p.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            let Some(score) = parse_bg_srd_version(fname) else {
                continue;
            };
            if best.as_ref().is_none_or(|(bscore, _)| score > *bscore) {
                best = Some((score, p));
            }
        }
        if let Some((_, p)) = best {
            return Some(p);
        }
    }
    None
}

/// Parses SEGA's CHUNITHM Surfride background scene (`CHU_UI_Common_BK_00_v*.srd`) directly from
/// the local game directory and returns Layer 0 (`L_Background_Default`) + `A_loop` as compact JSON
/// alongside a strict DDS allowlist derived from the scene's `TEX ` entries.
pub fn load_bg_scene(game_dir: &Path) -> Option<BgSceneData> {
    let path = find_best_bg_srd(game_dir)?;
    let tex_dir = find_texture_dir(game_dir);

    let meta = fs::metadata(&path).ok()?;
    if meta.len() < 16 || meta.len() > 16 * 1024 * 1024 {
        return None;
    }
    let data = fs::read(&path).ok()?;
    if data.len() < 16 || &data[0..4] != b"VTBF" {
        return None;
    }

    let mut chunks: Vec<([u8; 4], &[u8])> = Vec::new();
    let mut pos = 16usize;
    while pos + 8 <= data.len() {
        if &data[pos..pos + 4] != b"vtc0" {
            break;
        }
        let size = rd_u32_le(&data, pos + 4)? as usize;
        let Some(end) = pos.checked_add(8).and_then(|p| p.checked_add(size)) else {
            break;
        };
        if end > data.len() || size < 8 {
            break;
        }
        let body = &data[pos + 8..end];
        let ct = [body[0], body[1], body[2], body[3]];
        chunks.push((ct, body));
        pos = end;
    }

    let mut scene_w = 1920i32;
    let mut scene_h = 1080i32;
    let mut all_textures: Vec<(String, u32, u32, Vec<[i32; 4]>)> = Vec::new();

    if let Some(texl_idx) = chunks.iter().position(|(t, _)| t == b"TEXL") {
        for (ct, body) in &chunks[texl_idx..] {
            if ct == b"TEX " {
                let recs = parse_vtbf_records(body)?;
                if let Some(r) = recs.first() {
                    let name = r.first(0x61).and_then(|v| v.as_str()).unwrap_or("").to_owned();
                    let w = r.first(0x40).and_then(|v| v.as_i32()).unwrap_or(0).max(0) as u32;
                    let h = r.first(0x41).and_then(|v| v.as_i32()).unwrap_or(0).max(0) as u32;
                    all_textures.push((name, w, h, Vec::new()));
                }
            } else if ct == b"CROP" {
                if let Some(last) = all_textures.last_mut() {
                    let recs = parse_vtbf_records(body)?;
                    for r in recs {
                        for val in r.all(0x65) {
                            if let Some(vec) = val.as_vec() {
                                if vec.len() >= 4 {
                                    last.3.push([
                                        vec[0].as_i32().unwrap_or(0),
                                        vec[1].as_i32().unwrap_or(0),
                                        vec[2].as_i32().unwrap_or(0),
                                        vec[3].as_i32().unwrap_or(0),
                                    ]);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let mut layr_count = 0usize;
    let mut l0_end = chunks.len();
    for (i, (ct, _)) in chunks.iter().enumerate() {
        if ct == b"SCN " {
            if let Some(recs) = parse_vtbf_records(chunks[i].1) {
                if let Some(r) = recs.first() {
                    scene_w = r.first(0x40).and_then(|v| v.as_i32()).unwrap_or(1920);
                    scene_h = r.first(0x41).and_then(|v| v.as_i32()).unwrap_or(1080);
                }
            }
        } else if ct == b"LAYR" {
            layr_count += 1;
            if layr_count == 2 {
                l0_end = i;
                break;
            }
        }
    }
    if layr_count == 0 {
        return None;
    }

    let mut nodes: Vec<NodeInfo> = Vec::new();
    let mut total_frames = 6000i32;
    let mut anim_count = 0usize;
    let mut in_a_loop = false;
    let mut cur_mot_cid: Option<usize> = None;

    let mut tex_remap: HashMap<usize, usize> = HashMap::new();
    let mut out_textures: Vec<TextureInfo> = Vec::new();
    let mut dds_allowlist: HashMap<String, PathBuf> = HashMap::new();
    let mut map_tex = |raw_tid: usize| -> i32 {
        if let Some(&mapped) = tex_remap.get(&raw_tid) {
            return mapped as i32;
        }
        let Some((name, w, h, crops)) = all_textures.get(raw_tid) else {
            return -1;
        };
        let resolved = if let Some(legacy_key) = map_texture_key(name) {
            resolve_bg_dds_path(game_dir, legacy_key).map(|p| (legacy_key.to_owned(), p))
        } else if is_safe_dds_stem(name) {
            tex_dir.as_ref().and_then(|td| {
                let p = td.join(format!("{name}.dds"));
                if p.is_file() {
                    Some((name.clone(), p))
                } else {
                    None
                }
            })
        } else {
            None
        };
        let Some((key, dds_path)) = resolved else {
            return -1;
        };
        dds_allowlist.insert(key.clone(), dds_path);
        let idx = out_textures.len();
        out_textures.push(TextureInfo {
            key,
            w: *w,
            h: *h,
            crops: crops.clone(),
        });
        tex_remap.insert(raw_tid, idx);
        idx as i32
    };

    let mut i = 0usize;
    while i < l0_end {
        let (ct, body) = chunks[i];
        if &ct == b"NODE" {
            let recs = parse_vtbf_records(body)?;
            for r in recs {
                let name = r.first(0x03).and_then(|v| v.as_str()).unwrap_or("").to_owned();
                let ch = r.first(0x3c).and_then(|v| v.as_i32()).unwrap_or(-1);
                let sb = r.first(0x3d).and_then(|v| v.as_i32()).unwrap_or(-1);
                nodes.push(NodeInfo {
                    name,
                    ch,
                    sb,
                    tx: 0.0,
                    ty: 0.0,
                    rz: 0,
                    sx: 1.0,
                    sy: 1.0,
                    col: [255, 255, 255, 255],
                    cast: CastKind::Null,
                    tracks: Vec::new(),
                });
            }
        } else if &ct == b"TRS3" {
            let recs = parse_vtbf_records(body)?;
            for (idx, r) in recs.into_iter().enumerate() {
                let Some(node) = nodes.get_mut(idx) else {
                    break;
                };
                if let Some(pos_v) = r.first(0x37).and_then(|v| v.as_vec()) {
                    if pos_v.len() >= 2 {
                        node.tx = pos_v[0].as_f32().unwrap_or(0.0);
                        node.ty = pos_v[1].as_f32().unwrap_or(0.0);
                    }
                }
                if let Some(rot_v) = r.first(0x38).and_then(|v| v.as_vec()) {
                    if rot_v.len() >= 3 {
                        node.rz = rot_v[2].as_i32().unwrap_or(0);
                    }
                }
                if let Some(scl_v) = r.first(0x39).and_then(|v| v.as_vec()) {
                    if scl_v.len() >= 2 {
                        node.sx = scl_v[0].as_f32().unwrap_or(1.0);
                        node.sy = scl_v[1].as_f32().unwrap_or(1.0);
                    }
                }
                if let Some(col) = r.first(0x3a).and_then(|v| v.as_color()) {
                    node.col = col;
                }
            }
        } else if &ct == b"CIMG" {
            let recs = parse_vtbf_records(body)?;
            if let Some(r) = recs.first() {
                let cid = r.first(0x51).and_then(|v| v.as_i32()).unwrap_or(-1);
                let mut crefs: Vec<(usize, usize)> = Vec::new();
                if i + 1 < l0_end && &chunks[i + 1].0 == b"CREF" {
                    if let Some(crecs) = parse_vtbf_records(chunks[i + 1].1) {
                        if let Some(cr) = crecs.first() {
                            for v in cr.all(0x4a) {
                                if let Some(pair) = extract_pair(v) {
                                    crefs.push(pair);
                                }
                            }
                        }
                    }
                    i += 1;
                }
                if cid >= 0 {
                    if let Some(node) = nodes.get_mut(cid as usize) {
                        let w = r.first(0x40).and_then(|v| v.as_f32()).unwrap_or(0.0);
                        let h = r.first(0x41).and_then(|v| v.as_f32()).unwrap_or(0.0);
                        let px = r.first(0x42).and_then(|v| v.as_f32()).unwrap_or(0.0);
                        let py = r.first(0x43).and_then(|v| v.as_f32()).unwrap_or(0.0);
                        let cidx = r.first(0x46).and_then(|v| v.as_i32()).unwrap_or(0).max(0) as usize;
                        let vcols: Vec<[u8; 4]> = r.all(0x44).filter_map(|v| v.as_color()).collect();
                        let (tex_idx, crop_idx) = if let Some(&(rtid, crid)) = crefs.get(cidx) {
                            (map_tex(rtid), crid as i32)
                        } else {
                            (-1, 0)
                        };
                        let vc = if tex_idx < 0 {
                            let c0 = *vcols.first().unwrap_or(&[255, 255, 255, 255]);
                            let c2 = *vcols.get(2).unwrap_or(&c0);
                            vec![c0, c2]
                        } else {
                            let c0 = *vcols.first().unwrap_or(&[255, 255, 255, 255]);
                            if c0 != [255, 255, 255, 255] {
                                vec![c0]
                            } else {
                                Vec::new()
                            }
                        };
                        node.cast = CastKind::Img {
                            w,
                            h,
                            px,
                            py,
                            tex_idx,
                            crop_idx,
                            vc,
                        };
                    }
                }
            }
        } else if &ct == b"CSLI" {
            let recs = parse_vtbf_records(body)?;
            if let Some(r) = recs.first() {
                let cid = r.first(0x51).and_then(|v| v.as_i32()).unwrap_or(-1);
                let mut crefs: Vec<(usize, usize)> = Vec::new();
                let mut slic_recs: Vec<VtbfRecord> = Vec::new();
                if i + 1 < l0_end && &chunks[i + 1].0 == b"CREF" {
                    if let Some(crecs) = parse_vtbf_records(chunks[i + 1].1) {
                        if let Some(cr) = crecs.first() {
                            for v in cr.all(0x4a) {
                                if let Some(pair) = extract_pair(v) {
                                    crefs.push(pair);
                                }
                            }
                        }
                    }
                    i += 1;
                }
                if i + 1 < l0_end && &chunks[i + 1].0 == b"SLIC" {
                    slic_recs = parse_vtbf_records(chunks[i + 1].1).unwrap_or_default();
                    i += 1;
                }
                if cid >= 0 {
                    if let Some(node) = nodes.get_mut(cid as usize) {
                        let w = r.first(0x40).and_then(|v| v.as_f32()).unwrap_or(0.0);
                        let h = r.first(0x41).and_then(|v| v.as_f32()).unwrap_or(0.0);
                        let px = r.first(0x42).and_then(|v| v.as_f32()).unwrap_or(0.0);
                        let py = r.first(0x43).and_then(|v| v.as_f32()).unwrap_or(0.0);
                        let vc0 = r.first(0x44).and_then(|v| v.as_color()).unwrap_or([255, 255, 255, 255]);
                        let mut slices = Vec::with_capacity(slic_recs.len());
                        for sr in slic_recs {
                            let sw = sr.first(0x40).and_then(|v| v.as_i32()).unwrap_or(0);
                            let sh = sr.first(0x41).and_then(|v| v.as_i32()).unwrap_or(0);
                            let ci = sr.first(0x46).and_then(|v| v.as_i32()).unwrap_or(0).max(0) as usize;
                            let scol = sr.first(0x3a).and_then(|v| v.as_color()).unwrap_or([255, 255, 255, 255]);
                            let (tex_idx, crop_idx) = if let Some(&(rtid, crid)) = crefs.get(ci) {
                                (map_tex(rtid), crid as i32)
                            } else {
                                (-1, 0)
                            };
                            slices.push(SliceInfo {
                                sw,
                                sh,
                                tex_idx,
                                crop_idx,
                                col: scol,
                            });
                        }
                        node.cast = CastKind::Slice {
                            w,
                            h,
                            px,
                            py,
                            vc: if vc0 != [255, 255, 255, 255] { Some(vc0) } else { None },
                            slices,
                        };
                    }
                }
            }
        } else if &ct == b"ANIM" {
            anim_count += 1;
            if anim_count == 1 {
                in_a_loop = true;
                if let Some(recs) = parse_vtbf_records(body) {
                    if let Some(r) = recs.first() {
                        total_frames = r.first(0x56).and_then(|v| v.as_i32()).unwrap_or(6000);
                    }
                }
            } else {
                in_a_loop = false;
                cur_mot_cid = None;
            }
        } else if in_a_loop && &ct == b"MOT " {
            if let Some(recs) = parse_vtbf_records(body) {
                cur_mot_cid = recs
                    .first()
                    .and_then(|r| r.first(0x51))
                    .and_then(|v| v.as_i32())
                    .filter(|&c| c >= 0)
                    .map(|c| c as usize);
            }
        } else if in_a_loop && &ct == b"TRK " {
            if let Some(cid) = cur_mot_cid {
                if let Some(tr) = parse_vtbf_records(body).and_then(|v| v.into_iter().next()) {
                    let tp = tr.first(0x53).and_then(|v| v.as_i32()).unwrap_or(0);
                    let f0 = tr.first(0x58).and_then(|v| v.as_i32()).unwrap_or(0);
                    let f1 = tr.first(0x59).and_then(|v| v.as_i32()).unwrap_or(0);
                    let mut frames = Vec::new();
                    let mut vals = Vec::new();
                    let mut interps = Vec::new();
                    let mut in_t = Vec::new();
                    let mut out_t = Vec::new();
                    if i + 1 < l0_end && &chunks[i + 1].0 == b"KEY " {
                        if let Some(kr) = parse_vtbf_records(chunks[i + 1].1).and_then(|v| v.into_iter().next()) {
                            for v in kr.all(0x5a) {
                                if let Some(x) = v.as_i32() {
                                    frames.push(x);
                                }
                            }
                            for v in kr.all(0x5b) {
                                let fv = if tp == 5 {
                                    v.as_i32().unwrap_or(0) as f32
                                } else {
                                    v.as_f32().unwrap_or(0.0)
                                };
                                vals.push(fv);
                            }
                            for v in kr.all(0x5c) {
                                interps.push(v.as_i32().unwrap_or(1));
                            }
                            for v in kr.all(0x5d) {
                                in_t.push(v.as_f32().unwrap_or(0.0));
                            }
                            for v in kr.all(0x5e) {
                                out_t.push(v.as_f32().unwrap_or(0.0));
                            }
                        }
                        i += 1;
                    }
                    if let Some(node) = nodes.get_mut(cid) {
                        node.tracks.push(TrackInfo {
                            tp,
                            f0,
                            f1,
                            frames,
                            vals,
                            interps,
                            in_t,
                            out_t,
                        });
                    }
                }
            }
        }
        i += 1;
    }

    if nodes.is_empty() || out_textures.is_empty() {
        return None;
    }

    let mut out = String::with_capacity(65536);
    let _ = write!(
        out,
        "{{\"w\":{},\"h\":{},\"fps\":60,\"frames\":{},\"textures\":[",
        scene_w, scene_h, total_frames
    );
    for (ti, tex) in out_textures.iter().enumerate() {
        if ti > 0 {
            out.push(',');
        }
        out.push_str("{\"key\":");
        push_json_str(&mut out, &tex.key);
        let _ = write!(out, ",\"w\":{},\"h\":{},\"crops\":[", tex.w, tex.h);
        for (ci, c) in tex.crops.iter().enumerate() {
            if ci > 0 {
                out.push(',');
            }
            let _ = write!(out, "[{},{},{},{}]", c[0], c[1], c[2], c[3]);
        }
        out.push_str("]}");
    }
    out.push_str("],\"nodes\":[");
    for (ni, n) in nodes.iter().enumerate() {
        if ni > 0 {
            out.push(',');
        }
        out.push_str("{\"n\":");
        push_json_str(&mut out, &n.name);
        let _ = write!(out, ",\"ch\":{},\"sb\":{},\"tx\":", n.ch, n.sb);
        push_clean_f32(&mut out, n.tx);
        out.push_str(",\"ty\":");
        push_clean_f32(&mut out, n.ty);
        let _ = write!(out, ",\"rz\":{},\"sx\":", n.rz);
        push_clean_f32(&mut out, n.sx);
        out.push_str(",\"sy\":");
        push_clean_f32(&mut out, n.sy);
        out.push_str(",\"col\":");
        push_rgba(&mut out, n.col);
        match &n.cast {
            CastKind::Null => out.push_str(",\"kind\":0"),
            CastKind::Img {
                w,
                h,
                px,
                py,
                tex_idx,
                crop_idx,
                vc,
            } => {
                out.push_str(",\"kind\":1,\"w\":");
                push_clean_f32(&mut out, *w);
                out.push_str(",\"h\":");
                push_clean_f32(&mut out, *h);
                out.push_str(",\"px\":");
                push_clean_f32(&mut out, *px);
                out.push_str(",\"py\":");
                push_clean_f32(&mut out, *py);
                let _ = write!(out, ",\"tex\":{}", tex_idx);
                if *tex_idx >= 0 {
                    let _ = write!(out, ",\"crop\":{}", crop_idx);
                }
                if !vc.is_empty() {
                    out.push_str(",\"vc\":[");
                    for (vi, c) in vc.iter().enumerate() {
                        if vi > 0 {
                            out.push(',');
                        }
                        push_rgba(&mut out, *c);
                    }
                    out.push(']');
                }
            }
            CastKind::Slice {
                w,
                h,
                px,
                py,
                vc,
                slices,
            } => {
                out.push_str(",\"kind\":2,\"w\":");
                push_clean_f32(&mut out, *w);
                out.push_str(",\"h\":");
                push_clean_f32(&mut out, *h);
                out.push_str(",\"px\":");
                push_clean_f32(&mut out, *px);
                out.push_str(",\"py\":");
                push_clean_f32(&mut out, *py);
                if let Some(c) = vc {
                    out.push_str(",\"vc\":[");
                    push_rgba(&mut out, *c);
                    out.push(']');
                }
                out.push_str(",\"sl\":[");
                for (si, sl) in slices.iter().enumerate() {
                    if si > 0 {
                        out.push(',');
                    }
                    let _ = write!(out, "[{},{},{},{},", sl.sw, sl.sh, sl.tex_idx, sl.crop_idx);
                    push_rgba(&mut out, sl.col);
                    out.push(']');
                }
                out.push(']');
            }
        }
        if !n.tracks.is_empty() {
            out.push_str(",\"tr\":[");
            for (ti, tr) in n.tracks.iter().enumerate() {
                if ti > 0 {
                    out.push(',');
                }
                let _ = write!(out, "{{\"tp\":{},\"f0\":{},\"f1\":{},\"f\":[", tr.tp, tr.f0, tr.f1);
                for (fi, f) in tr.frames.iter().enumerate() {
                    if fi > 0 {
                        out.push(',');
                    }
                    let _ = write!(out, "{}", f);
                }
                out.push_str("],\"v\":[");
                for (vi, v) in tr.vals.iter().enumerate() {
                    if vi > 0 {
                        out.push(',');
                    }
                    push_clean_f32(&mut out, *v);
                }
                out.push_str("],\"i\":[");
                for (ii, iv) in tr.interps.iter().enumerate() {
                    if ii > 0 {
                        out.push(',');
                    }
                    let _ = write!(out, "{}", iv);
                }
                out.push_str("],\"it\":[");
                for (ki, kv) in tr.in_t.iter().enumerate() {
                    if ki > 0 {
                        out.push(',');
                    }
                    push_clean_f32(&mut out, *kv);
                }
                out.push_str("],\"ot\":[");
                for (ki, kv) in tr.out_t.iter().enumerate() {
                    if ki > 0 {
                        out.push(',');
                    }
                    push_clean_f32(&mut out, *kv);
                }
                out.push_str("]}");
            }
            out.push(']');
        }
        out.push('}');
    }
    out.push_str("]}");

    Some(BgSceneData {
        json: out.into_bytes(),
        dds_allowlist,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dds_stem_sanitizer_rejects_traversal_and_special_chars() {
        assert!(is_safe_dds_stem("CHU_UI_Common_BK_00_x_verse_x"));
        assert!(is_safe_dds_stem("bg-mate"));
        assert!(!is_safe_dds_stem(""));
        assert!(!is_safe_dds_stem("../secret"));
        assert!(!is_safe_dds_stem("a/b"));
        assert!(!is_safe_dds_stem("a\\b"));
        assert!(!is_safe_dds_stem("a.dds"));
        assert!(!is_safe_dds_stem("a b"));
    }

    #[test]
    fn find_best_bg_srd_picks_highest_version() {
        let tmp = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("test_tmp_srd_pick");
        let _ = fs::remove_dir_all(&tmp);
        let bg_dir = tmp
            .join("data")
            .join("surfboard")
            .join("common")
            .join("commonBackGround");
        fs::create_dir_all(&bg_dir).unwrap();
        fs::write(bg_dir.join("CHU_UI_Common_BK_00.srd"), b"0").unwrap();
        fs::write(bg_dir.join("CHU_UI_Common_BK_00_v9.srd"), b"9").unwrap();
        fs::write(bg_dir.join("CHU_UI_Common_BK_00_v11.srd"), b"11").unwrap();
        fs::write(bg_dir.join("CHU_UI_Common_BK_00_v12.srd"), b"12").unwrap();

        let picked = find_best_bg_srd(&tmp).unwrap();
        assert_eq!(
            picked.file_name().and_then(|s| s.to_str()),
            Some("CHU_UI_Common_BK_00_v12.srd")
        );
        let _ = fs::remove_dir_all(&tmp);
    }
}

use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

pub const MUSIC_VERSION_NAMES: [&str; 22] = [
    "ORIGIN",
    "ORIGIN PLUS",
    "AIR",
    "AIR PLUS",
    "STAR",
    "STAR PLUS",
    "AMAZON",
    "AMAZON PLUS",
    "CRYSTAL",
    "CRYSTAL PLUS",
    "PARADISE",
    "PARADISE LOST",
    "NEW",
    "NEW PLUS",
    "SUN",
    "SUN PLUS",
    "LUMINOUS",
    "LUMINOUS PLUS",
    "VERSE",
    "X-VERSE",
    "X-VERSE-X",
    "MATE",
];

pub const MUSIC_CATS: [(i32, &str); 7] = [
    (0, "POPS & ANIME"),
    (2, "niconico"),
    (3, "東方Project"),
    (6, "VARIETY"),
    (7, "イロドリミドリ"),
    (9, "ゲキマイ"),
    (5, "ORIGINAL"),
];

pub fn ver_name(ver_id: i32) -> &'static str {
    if (0..22).contains(&ver_id) {
        MUSIC_VERSION_NAMES[ver_id as usize]
    } else {
        "MATE"
    }
}

pub fn cat_name(cat_id: i32) -> &'static str {
    for &(id, name) in &MUSIC_CATS {
        if id == cat_id {
            return name;
        }
    }
    "ORIGINAL"
}

fn map_cat_id(raw_id: i32) -> Option<i32> {
    match raw_id {
        1 => Some(6), // GAME -> VARIETY
        8 => Some(5), // 言ノ葉Project -> ORIGINAL
        0 | 2 | 3 | 6 | 7 | 9 | 5 => Some(raw_id),
        _ => None,
    }
}

#[derive(Clone, Copy, Default)]
pub struct FumenInfo {
    pub enabled: bool,
    pub level: u8,
    pub dec: u8,
}

#[derive(Clone)]
pub struct MusicSong {
    pub id: i32,
    pub ver_id: i32,
    pub cats: Vec<i32>,
    pub is_we: bool,
    pub we_stars: u8,
    pub title: String,
    pub sort_name: String,
    pub artist: String,
    pub we_tag: String,
    pub fumens: [FumenInfo; 6],
    pub max_const: f64,
    pub jacket_path: Option<PathBuf>,
}

#[derive(Default)]
pub struct MusicDb {
    pub songs: Vec<MusicSong>,
    pub json_buf: Arc<Vec<u8>>,
}

fn is_safe_rel_path(rel: &str) -> bool {
    if rel.is_empty() || rel.starts_with('/') || rel.starts_with('\\') {
        return false;
    }
    let mut has_component = false;
    for comp in Path::new(rel).components() {
        match comp {
            Component::Normal(_) => has_component = true,
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    has_component
}

fn xml_unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos..];
        if let Some(stripped) = after.strip_prefix("&amp;") {
            out.push('&');
            rest = stripped;
        } else if let Some(stripped) = after.strip_prefix("&lt;") {
            out.push('<');
            rest = stripped;
        } else if let Some(stripped) = after.strip_prefix("&gt;") {
            out.push('>');
            rest = stripped;
        } else if let Some(stripped) = after.strip_prefix("&quot;") {
            out.push('"');
            rest = stripped;
        } else if let Some(stripped) = after.strip_prefix("&apos;") {
            out.push('\'');
            rest = stripped;
        } else {
            out.push('&');
            rest = &after[1..];
        }
    }
    out.push_str(rest);
    out
}

fn extract_tag(hay: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let s = hay.find(&open)? + open.len();
    let e = hay[s..].find(&close)? + s;
    Some(xml_unescape(&hay[s..e]))
}

fn find_block<'a>(hay: &'a str, tag: &str, start: usize) -> Option<(&'a str, usize)> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let rel_s = hay[start..].find(&open)?;
    let vs = start + rel_s + open.len();
    let rel_e = hay[vs..].find(&close)?;
    let ve = vs + rel_e;
    Some((&hay[vs..ve], ve + close.len()))
}

fn parse_music_xml(xml_path: &Path, dir_path: &Path) -> Option<MusicSong> {
    let meta = fs::metadata(xml_path).ok()?;
    if meta.len() == 0 || meta.len() > 512 * 1024 {
        return None;
    }
    let raw = fs::read(xml_path).ok()?;
    let xml = String::from_utf8_lossy(&raw);

    if extract_tag(&xml, "disableFlag").as_deref() == Some("true") {
        return None;
    }

    let (name_blk, _) = find_block(&xml, "name", 0)?;
    let id: i32 = extract_tag(name_blk, "id")?.trim().parse().ok()?;
    let title = extract_tag(name_blk, "str").unwrap_or_default();
    let sort_name = extract_tag(&xml, "sortName").unwrap_or_default();

    let artist = find_block(&xml, "artistName", 0)
        .and_then(|(b, _)| extract_tag(b, "str"))
        .unwrap_or_default();

    let ver_id = find_block(&xml, "releaseTagName", 0)
        .and_then(|(b, _)| extract_tag(b, "id"))
        .and_then(|v| v.trim().parse::<i32>().ok())
        .unwrap_or(21);

    let mut cats = Vec::with_capacity(4);
    if let Some((g_blk, _)) = find_block(&xml, "genreNames", 0) {
        let mut gpos = 0usize;
        while let Some((sb, next)) = find_block(g_blk, "StringID", gpos) {
            gpos = next;
            if let Some(cid_s) = extract_tag(sb, "id") {
                if let Ok(raw_cid) = cid_s.trim().parse::<i32>() {
                    if let Some(mapped) = map_cat_id(raw_cid) {
                        if !cats.contains(&mapped) && cats.len() < 4 {
                            cats.push(mapped);
                        }
                    }
                }
            }
        }
    }
    if cats.is_empty() {
        cats.push(5);
    }

    let mut is_we = false;
    let mut we_tag = String::new();
    if let Some((we_blk, _)) = find_block(&xml, "worldsEndTagName", 0) {
        if let Some(weid) = extract_tag(we_blk, "id").and_then(|s| s.trim().parse::<i32>().ok()) {
            if weid != -1 {
                is_we = true;
                we_tag = extract_tag(we_blk, "str").unwrap_or_default();
            }
        }
    }

    let we_stars = extract_tag(&xml, "starDifType")
        .and_then(|s| s.trim().parse::<u8>().ok())
        .unwrap_or(0);

    let mut fumens = [FumenInfo::default(); 6];
    let mut max_const = 0.0f64;
    if let Some((f_blk, _)) = find_block(&xml, "fumens", 0) {
        let mut fpos = 0usize;
        while let Some((fb, next)) = find_block(f_blk, "MusicFumenData", fpos) {
            fpos = next;
            if extract_tag(fb, "enable").as_deref() != Some("true") {
                continue;
            }
            let tid = find_block(fb, "type", 0)
                .and_then(|(tb, _)| extract_tag(tb, "id"))
                .and_then(|s| s.trim().parse::<usize>().ok());
            if let Some(tid) = tid {
                if tid < 6 {
                    let lv = extract_tag(fb, "level")
                        .and_then(|s| s.trim().parse::<u8>().ok())
                        .unwrap_or(0);
                    let dec = extract_tag(fb, "levelDecimal")
                        .and_then(|s| s.trim().parse::<u8>().ok())
                        .unwrap_or(0);
                    fumens[tid] = FumenInfo { enabled: true, level: lv, dec };
                    if tid < 5 {
                        let c = lv as f64 + dec as f64 / 100.0;
                        if c > max_const {
                            max_const = c;
                        }
                    }
                }
            }
        }
    }

    let jacket_path = find_block(&xml, "jaketFile", 0)
        .and_then(|(jb, _)| extract_tag(jb, "path"))
        .filter(|p| is_safe_rel_path(p))
        .map(|rel| dir_path.join(rel));

    Some(MusicSong {
        id,
        ver_id,
        cats,
        is_we,
        we_stars,
        title,
        sort_name,
        artist,
        we_tag,
        fumens,
        max_const,
        jacket_path,
    })
}

pub fn push_json_str(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn scan_music_dir(root: &Path, songs: &mut Vec<MusicSong>, by_id: &mut HashMap<i32, usize>) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let xml_path = p.join("Music.xml");
        if let Some(song) = parse_music_xml(&xml_path, &p) {
            if let Some(&idx) = by_id.get(&song.id) {
                songs[idx] = song;
            } else {
                by_id.insert(song.id, songs.len());
                songs.push(song);
            }
        }
    }
}

impl MusicDb {
    pub fn load(game_dir: &Path) -> Self {
        let mut songs = Vec::with_capacity(2560);
        let mut by_id = HashMap::with_capacity(2560);

        let a000_parent = game_dir.join("..").join("data").join("A000").join("music");
        if a000_parent.is_dir() {
            scan_music_dir(&a000_parent, &mut songs, &mut by_id);
        } else {
            let a000_local = game_dir.join("data").join("A000").join("music");
            scan_music_dir(&a000_local, &mut songs, &mut by_id);
        }

        let opt_root = game_dir.join("option");
        if let Ok(entries) = fs::read_dir(&opt_root) {
            let mut opt_dirs: Vec<String> = entries
                .flatten()
                .filter(|e| e.path().is_dir())
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| !n.starts_with('.'))
                .collect();
            opt_dirs.sort_by_key(|a| a.to_ascii_lowercase());
            for name in opt_dirs {
                let omusic = opt_root.join(&name).join("music");
                scan_music_dir(&omusic, &mut songs, &mut by_id);
            }
        }

        songs.sort_unstable_by_key(|s| s.id);
        let json_buf = Arc::new(build_json(&songs).into_bytes());
        Self { songs, json_buf }
    }

    pub fn find(&self, id: i32) -> Option<&MusicSong> {
        self.songs.binary_search_by_key(&id, |s| s.id).ok().map(|i| &self.songs[i])
    }
}

fn build_json(songs: &[MusicSong]) -> String {
    const DIFF_KEYS: [&str; 6] = ["basic", "advanced", "expert", "master", "ultima", "worldsend"];
    let mut jb = String::with_capacity(songs.len() * 240 + 2048);

    let _ = write!(jb, "{{\"count\":{},\"versions\":[", songs.len());
    for (i, name) in MUSIC_VERSION_NAMES.iter().enumerate() {
        if i > 0 {
            jb.push(',');
        }
        let _ = write!(jb, "{{\"id\":{},\"name\":", i);
        push_json_str(&mut jb, name);
        jb.push('}');
    }
    jb.push_str("],\"categories\":[");
    for (i, &(id, name)) in MUSIC_CATS.iter().enumerate() {
        if i > 0 {
            jb.push(',');
        }
        let _ = write!(jb, "{{\"id\":{},\"name\":", id);
        push_json_str(&mut jb, name);
        jb.push('}');
    }
    jb.push_str("],\"songs\":[");

    for (i, s) in songs.iter().enumerate() {
        if i > 0 {
            jb.push(',');
        }
        let _ = write!(jb, "{{\"id\":{},\"title\":", s.id);
        push_json_str(&mut jb, &s.title);
        jb.push_str(",\"sort\":");
        push_json_str(&mut jb, &s.sort_name);
        jb.push_str(",\"artist\":");
        push_json_str(&mut jb, &s.artist);
        let _ = write!(jb, ",\"ver\":{},\"verName\":", s.ver_id);
        push_json_str(&mut jb, ver_name(s.ver_id));

        jb.push_str(",\"cats\":[");
        for (c, &cid) in s.cats.iter().enumerate() {
            if c > 0 {
                jb.push(',');
            }
            let _ = write!(jb, "{}", cid);
        }
        jb.push_str("],\"catNames\":[");
        for (c, &cid) in s.cats.iter().enumerate() {
            if c > 0 {
                jb.push(',');
            }
            push_json_str(&mut jb, cat_name(cid));
        }
        let _ = write!(jb, "],\"we\":{},\"weTag\":", if s.is_we { "true" } else { "false" });
        push_json_str(&mut jb, &s.we_tag);
        let _ = write!(
            jb,
            ",\"weStars\":{},\"maxConst\":{:.2},\"diffs\":{{",
            s.we_stars, s.max_const
        );

        let mut first_d = true;
        for (d, info) in s.fumens.iter().enumerate() {
            if !info.enabled {
                continue;
            }
            if !first_d {
                jb.push(',');
            }
            first_d = false;
            let _ = write!(jb, "\"{}\":{{\"lv\":", DIFF_KEYS[d]);
            if d == 5 {
                let tag = if s.we_tag.is_empty() { "WE" } else { &s.we_tag };
                push_json_str(&mut jb, tag);
                let _ = write!(jb, ",\"stars\":{},\"const\":0}}", s.we_stars);
            } else {
                let lv_str = if info.dec >= 50 {
                    format!("{}+", info.level)
                } else {
                    format!("{}", info.level)
                };
                let cval = info.level as f64 + info.dec as f64 / 100.0;
                push_json_str(&mut jb, &lv_str);
                let _ = write!(jb, ",\"const\":{:.2}}}", cval);
            }
        }
        jb.push_str("}}");
    }

    jb.push_str("]}");
    jb
}

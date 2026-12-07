use crate::dds::{decode_jacket_bmp150, load_ui_asset_png, load_version_logo_png, resolve_bg_dds_path};
use crate::music_db::{push_json_str, MusicDb, MUSIC_CATS};
use crate::net_ip::detect_lan_ips;
use crate::qr::{print_console_qr, qr_to_svg};
use crate::srd::{is_safe_dds_stem, load_bg_scene};
use crate::state::{
    JukeboxRuntime, ACK_BUSY_ANIMATING, ACK_OK_JUMPED, ACK_SONG_NOT_FOUND,
};
use crate::win32::{
    accept, bind, closesocket, htonl, htons, listen, recv, select, setsockopt, to_wide_null,
    GetCurrentThread, GetTickCount, SetThreadPriority, WaitForSingleObject, WSACleanup, WSASend,
    WSASocketA, WSAStartup, WritePrivateProfileStringW, AF_INET, FD_SET, HANDLE, INVALID_SOCKET,
    IPPROTO_TCP, SOCKADDR_IN, SOCKET, SOCKET_ERROR, SOCK_STREAM, SOL_SOCKET, SO_RCVTIMEO,
    SO_REUSEADDR, SO_SNDTIMEO, THREAD_PRIORITY_BELOW_NORMAL, TIMEVAL, WSABUF, WSADATA,
};
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::fs;
use std::io::Read;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex};

static ASSET_INDEX_HTML: &[u8] = include_bytes!("../web/index.html");
static ASSET_QR_HTML: &[u8] = include_bytes!("../web/qr.html");
static ASSET_STYLES_CSS: &[u8] = include_bytes!("../web/styles.css");
static ASSET_APP_JS: &[u8] = include_bytes!("../web/app.js");
static ASSET_BACKDROP_JS: &[u8] = include_bytes!("../web/backdrop.js");
static ASSET_ALIASES_JSON: &[u8] = include_bytes!("../aliases.json");

fn send_all(s: SOCKET, data: &[u8]) -> bool {
    let mut off = 0usize;
    while off < data.len() {
        let chunk = (data.len() - off).min(65536);
        let mut wb = WSABUF {
            len: chunk as u32,
            buf: unsafe { data.as_ptr().add(off) as *mut u8 },
        };
        let mut sent = 0u32;
        let rc = unsafe {
            WSASend(
                s,
                &mut wb,
                1,
                &mut sent,
                0,
                core::ptr::null_mut(),
                core::ptr::null_mut(),
            )
        };
        if rc == SOCKET_ERROR || sent == 0 {
            return false;
        }
        off += sent as usize;
    }
    true
}

fn send_response_ex(
    s: SOCKET,
    code: u16,
    reason: &str,
    ctype: &str,
    body: &[u8],
    cache_ctl: &str,
    head_only: bool,
) {
    let hdr = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\n\
         X-Content-Type-Options: nosniff\r\nCache-Control: {}\r\nConnection: close\r\n\r\n",
        code,
        reason,
        ctype,
        body.len(),
        cache_ctl
    );
    if send_all(s, hdr.as_bytes()) && !head_only && !body.is_empty() {
        send_all(s, body);
    }
}

fn send_json(s: SOCKET, code: u16, json: &str) {
    let reason = match code {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        429 => "Too Many Requests",
        _ => "Error",
    };
    send_response_ex(
        s,
        code,
        reason,
        "application/json; charset=utf-8",
        json.as_bytes(),
        "no-store",
        false,
    );
}

fn url_decode(src: &str) -> String {
    let b = src.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0usize;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = |c: u8| -> Option<u8> {
                match c {
                    b'0'..=b'9' => Some(c - b'0'),
                    b'a'..=b'f' => Some(c - b'a' + 10),
                    b'A'..=b'F' => Some(c - b'A' + 10),
                    _ => None,
                }
            };
            if let (Some(hi), Some(lo)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn append_history_json(rt: &JukeboxRuntime, out: &mut String) {
    out.push('[');
    if let Ok(guard) = rt.shared.lock() {
        for (i, it) in guard.history.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str("{\"ts\":");
            push_json_str(out, &it.ts);
            let _ = write!(out, ",\"music_id\":{},\"title\":", it.music_id);
            push_json_str(out, &it.title);
            let _ = write!(
                out,
                ",\"ok\":{},\"code\":",
                if it.ok { "true" } else { "false" }
            );
            push_json_str(out, &it.code);
            out.push_str(",\"message\":");
            push_json_str(out, &it.message);
            out.push('}');
        }
    }
    out.push(']');
}

fn handle_aliases(s: SOCKET, rt: &JukeboxRuntime, head_only: bool) {
    let alias_candidates = [
        rt.cfg.dll_dir.join("aliases.json"),
        rt.cfg
            .game_dir
            .join("mods")
            .join("config")
            .join("aliases.json"),
        rt.cfg.game_dir.join("aliases.json"),
    ];
    for custom_path in alias_candidates {
        let Ok(meta) = fs::metadata(&custom_path) else {
            continue;
        };
        if meta.len() == 0 || meta.len() >= 2 * 1024 * 1024 {
            continue;
        }
        if let Ok(bytes) = fs::read(&custom_path) {
            if !bytes.is_empty() && bytes.len() < 2 * 1024 * 1024 {
                send_response_ex(
                    s,
                    200,
                    "OK",
                    "application/json; charset=utf-8",
                    &bytes,
                    "no-cache",
                    head_only,
                );
                return;
            }
        }
    }
    send_response_ex(
        s,
        200,
        "OK",
        "application/json; charset=utf-8",
        ASSET_ALIASES_JSON,
        "no-cache",
        head_only,
    );
}

fn handle_info(s: SOCKET, rt: &JukeboxRuntime, head_only: bool) {
    let ips = detect_lan_ips(&rt.cfg.override_ip);
    let (song_cnt, versions) = if let Ok(mut guard) = rt.shared.lock() {
        guard.lan_ips = ips.clone();
        (guard.db.songs.len(), guard.db.versions.clone())
    } else {
        (0, Vec::new())
    };

    let mut jb = String::with_capacity(2048);
    let _ = write!(jb, "{{\"port\":{},\"ips\":[", rt.cfg.port);
    for (i, ip) in ips.iter().enumerate() {
        if i > 0 {
            jb.push(',');
        }
        push_json_str(&mut jb, ip);
    }
    jb.push_str("],\"urls\":[");
    for (i, ip) in ips.iter().enumerate() {
        if i > 0 {
            jb.push(',');
        }
        let u = format!("http://{}:{}/", ip, rt.cfg.port);
        push_json_str(&mut jb, &u);
    }
    let primary = format!(
        "http://{}:{}/",
        ips.first().map(|s| s.as_str()).unwrap_or("127.0.0.1"),
        rt.cfg.port
    );
    jb.push_str("],\"primary_url\":");
    push_json_str(&mut jb, &primary);
    let _ = write!(jb, ",\"song_count\":{},\"versions\":[", song_cnt);
    for (i, (id, name)) in versions.iter().enumerate() {
        if i > 0 {
            jb.push(',');
        }
        let _ = write!(jb, "{{\"id\":{},\"name\":", id);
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
    let ui_style = if rt.ui_style_arcade.load(Ordering::Acquire) {
        "arcade"
    } else {
        "flat"
    };
    let hook_ok = if crate::hook::is_hook_installed() {
        "true"
    } else {
        "false"
    };
    let _ = write!(jb, "],\"ui_style\":\"{}\",\"hook_installed\":{},\"loader\":", ui_style, hook_ok);
    push_json_str(&mut jb, rt.cfg.loader_name);
    jb.push('}');
    send_response_ex(
        s,
        200,
        "OK",
        "application/json; charset=utf-8",
        jb.as_bytes(),
        "no-store",
        head_only,
    );
}

fn send_themed_html(s: SOCKET, rt: &JukeboxRuntime, raw_html: &[u8], head_only: bool) {
    let is_arcade = rt.ui_style_arcade.load(Ordering::Acquire);
    let html_str = String::from_utf8_lossy(raw_html);
    let replacement = if is_arcade {
        "<html lang=\"zh-CN\" data-ui-style=\"arcade\" data-server-style=\"arcade\">"
    } else {
        "<html lang=\"zh-CN\" data-server-style=\"flat\">"
    };
    let out = html_str.replacen("<html lang=\"zh-CN\">", replacement, 1);
    send_response_ex(
        s,
        200,
        "OK",
        "text/html; charset=utf-8",
        out.as_bytes(),
        "no-cache",
        head_only,
    );
}

fn extract_json_style(body: &str) -> Option<&str> {
    let pos = body.find("\"style\"").or_else(|| body.find("style"))?;
    let colon = body[pos..].find(':')? + pos + 1;
    let trimmed = body[colon..].trim_start();
    if let Some(rest) = trimmed.strip_prefix('"') {
        let end = rest.find('"')?;
        Some(&rest[..end])
    } else {
        let end = trimmed
            .find(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
            .unwrap_or(trimmed.len());
        Some(&trimmed[..end])
    }
}

fn handle_set_ui_style(s: SOCKET, rt: &JukeboxRuntime, body: &str) {
    let style_val = extract_json_style(body).unwrap_or("");
    let is_arcade = match style_val {
        "arcade" => true,
        "flat" => false,
        _ => {
            send_json(s, 400, "{\"ok\":false,\"message\":\"invalid style\"}");
            return;
        }
    };
    let style_name = if is_arcade { "arcade" } else { "flat" };
    let prev_arcade = rt.ui_style_arcade.swap(is_arcade, Ordering::AcqRel);
    if prev_arcade != is_arcade {
        let sec_w = to_wide_null(&rt.cfg.ini_section);
        let key_w = to_wide_null("ui_style");
        let val_w = to_wide_null(style_name);
        let path_w = to_wide_null(&rt.cfg.ini_path.to_string_lossy());
        unsafe {
            WritePrivateProfileStringW(
                sec_w.as_ptr(),
                key_w.as_ptr(),
                val_w.as_ptr(),
                path_w.as_ptr(),
            );
        }
    }
    let resp = format!("{{\"ok\":true,\"style\":\"{}\"}}", style_name);
    send_json(s, 200, &resp);
}

fn handle_status(s: SOCKET, rt: &JukeboxRuntime, head_only: bool) {
    let in_sel = rt.is_in_select();
    let ps_st = rt.play_select_state.load(Ordering::Relaxed);
    let im_st = rt.impl_state.load(Ordering::Relaxed);
    let cur_mid = rt.cur_music_id.load(Ordering::Relaxed);
    let cur_diff = rt.cur_diff.load(Ordering::Relaxed);
    let cur_tab = rt.cur_cat_tab.load(Ordering::Relaxed);
    let cur_idx = rt.cur_music_idx.load(Ordering::Relaxed);

    let hook_ok = if crate::hook::is_hook_installed() {
        "true"
    } else {
        "false"
    };
    let mut jb = String::with_capacity(1024);
    let _ = write!(
        jb,
        "{{\"game_running\":true,\"in_select\":{},\"hook_installed\":{},\"loader\":",
        if in_sel { "true" } else { "false" },
        hook_ok
    );
    push_json_str(&mut jb, rt.cfg.loader_name);
    jb.push_str(",\"hook_profile\":");
    if let Some(prof) = crate::hook::resolved_summary() {
        push_json_str(&mut jb, &prof);
    } else {
        jb.push_str("null");
    }
    let _ = write!(
        jb,
        ",\"play_select_state\":{},\
         \"impl_state\":{},\"cur_music_id\":{},\"cur_diff\":{},\
         \"cur_cat_tab\":{},\"cur_music_idx\":{},\"cur_song\":",
        ps_st,
        im_st,
        cur_mid,
        cur_diff,
        cur_tab,
        cur_idx
    );

    let cur_song = if cur_mid >= 0 {
        rt.shared
            .lock()
            .ok()
            .and_then(|g| g.db.find(cur_mid).map(|song| (song.id, song.title.clone(), song.artist.clone(), song.ver_name.clone())))
    } else {
        None
    };

    if let Some((id, title, artist, vname)) = cur_song {
        let _ = write!(jb, "{{\"id\":{},\"title\":", id);
        push_json_str(&mut jb, &title);
        jb.push_str(",\"artist\":");
        push_json_str(&mut jb, &artist);
        jb.push_str(",\"verName\":");
        push_json_str(&mut jb, &vname);
        jb.push('}');
    } else {
        jb.push_str("null");
    }

    jb.push_str(",\"history\":");
    append_history_json(rt, &mut jb);
    jb.push('}');
    send_response_ex(
        s,
        200,
        "OK",
        "application/json; charset=utf-8",
        jb.as_bytes(),
        "no-store",
        head_only,
    );
}

fn extract_json_music_id(body: &str) -> Option<i32> {
    let pos = body.find("music_id")?;
    let colon = body[pos..].find(':')? + pos + 1;
    let trimmed = body[colon..].trim_start();
    let end = trimmed
        .find(|c: char| !c.is_ascii_digit() && c != '-')
        .unwrap_or(trimmed.len());
    trimmed[..end].parse::<i32>().ok()
}

fn handle_request_jump(s: SOCKET, rt: &JukeboxRuntime, body: &str) {
    let Some(music_id) = extract_json_music_id(body) else {
        send_json(s, 400, "{\"ok\":false,\"message\":\"invalid music_id\"}");
        return;
    };

    let song_meta = rt.shared.lock().ok().and_then(|g| {
        g.db.find(music_id).map(|song| {
            (
                song.title.clone(),
                song.artist.clone(),
                song.ver_name.clone(),
                song.is_we,
                song.we_tag.clone(),
            )
        })
    });

    let Some((song_title, song_artist, song_ver, song_we, song_wetag)) = song_meta else {
        send_json(s, 404, "{\"ok\":false,\"code\":\"UNKNOWN_SONG\",\"message\":\"曲库中未找到该曲目\"}");
        return;
    };

    let mut ok = false;
    let mut code = "NOT_IN_SELECT";
    let mut msg = "游戏当前不在选歌界面，未执行跳转";
    let mut ack_tab = -1i32;
    let mut ack_idx = -1i32;
    let mut ack_mid = -1i32;

    {
        let _jump_guard = rt.jump_lock.lock();
        if rt.is_in_select() {
            rt.reset_ack();
            rt.req_music_id.store(music_id, Ordering::Relaxed);
            let mut seq = rt.req_seq.fetch_add(1, Ordering::AcqRel) + 1;
            if seq == 0 {
                seq = rt.req_seq.fetch_add(1, Ordering::AcqRel) + 1;
            }
            let ev = rt.ack_event.load(Ordering::Acquire);
            if ev != 0 {
                unsafe {
                    WaitForSingleObject(ev as HANDLE, 1000);
                }
            }
            if rt.ack_seq.load(Ordering::Acquire) == seq {
                let st = rt.ack_status.load(Ordering::Relaxed);
                ack_tab = rt.ack_cat_tab.load(Ordering::Relaxed);
                ack_idx = rt.ack_music_idx.load(Ordering::Relaxed);
                ack_mid = rt.ack_music_id.load(Ordering::Relaxed);
                if st == ACK_OK_JUMPED {
                    ok = true;
                    code = "OK_JUMPED";
                    msg = "已在游戏中跳转到目标曲目";
                } else if st == ACK_SONG_NOT_FOUND {
                    code = "SONG_NOT_FOUND";
                    msg = "当前游戏曲目列表内未找到该曲目";
                } else if st == ACK_BUSY_ANIMATING {
                    code = "BUSY_ANIMATING";
                    msg = "游戏正在切换列表动画中，请稍后再试";
                }
            } else {
                code = "TIMEOUT";
                msg = "等待游戏响应超时（可能已离开选歌界面）";
            }
        }
    }

    rt.push_history(music_id, &song_title, ok, code, msg);

    let mut jb = String::with_capacity(512);
    let _ = write!(jb, "{{\"ok\":{},\"code\":", if ok { "true" } else { "false" });
    push_json_str(&mut jb, code);
    jb.push_str(",\"message\":");
    push_json_str(&mut jb, msg);
    let _ = write!(
        jb,
        ",\"cat_tab\":{},\"music_idx\":{},\"music_id\":{},\"song\":{{\"id\":{},\"title\":",
        ack_tab, ack_idx, ack_mid, music_id
    );
    push_json_str(&mut jb, &song_title);
    jb.push_str(",\"artist\":");
    push_json_str(&mut jb, &song_artist);
    jb.push_str(",\"verName\":");
    push_json_str(&mut jb, &song_ver);
    let _ = write!(jb, ",\"we\":{},\"weTag\":", if song_we { "true" } else { "false" });
    push_json_str(&mut jb, &song_wetag);
    jb.push_str("},\"history\":");
    append_history_json(rt, &mut jb);
    jb.push('}');
    send_json(s, 200, &jb);
}

static DECODE_LOCK: Mutex<()> = Mutex::new(());
const MAX_ASSET_CACHE_BYTES: usize = 16 * 1024 * 1024;

fn handle_ui_asset(s: SOCKET, rt: &JukeboxRuntime, raw_key: &str, head_only: bool) {
    let key = raw_key.strip_suffix(".png").unwrap_or(raw_key);
    if key.contains('/') || key.contains('\\') || key.contains("..") {
        send_json(s, 404, "{\"error\":\"invalid asset\"}");
        return;
    }

    if let Some(cached) = rt
        .shared
        .lock()
        .ok()
        .and_then(|g| g.asset_cache.get(key).cloned())
    {
        send_response_ex(
            s,
            200,
            "OK",
            "image/png",
            &cached,
            "public, max-age=86400",
            head_only,
        );
        return;
    }

    let _decode_guard = DECODE_LOCK.lock();
    if let Some(cached) = rt
        .shared
        .lock()
        .ok()
        .and_then(|g| g.asset_cache.get(key).cloned())
    {
        drop(_decode_guard);
        send_response_ex(
            s,
            200,
            "OK",
            "image/png",
            &cached,
            "public, max-age=86400",
            head_only,
        );
        return;
    }

    let png_res = if key == "logo-current" {
        let max_ver = rt
            .shared
            .lock()
            .ok()
            .and_then(|g| {
                g.db.songs
                    .iter()
                    .map(|song| song.ver_id)
                    .filter(|v| (0..22).contains(v))
                    .max()
            });
        match max_ver {
            Some(v) => load_version_logo_png(&rt.cfg.game_dir, v),
            None => None,
        }
    } else {
        load_ui_asset_png(&rt.cfg.game_dir, key)
    };
    if let Some(png) = png_res {
        let arc = Arc::new(png);
        if arc.len() <= MAX_ASSET_CACHE_BYTES {
            if let Ok(mut guard) = rt.shared.lock() {
                let total: usize = guard.asset_cache.values().map(|v| v.len()).sum();
                if total + arc.len() > MAX_ASSET_CACHE_BYTES {
                    guard.asset_cache.clear();
                }
                guard.asset_cache.insert(key.to_owned(), Arc::clone(&arc));
            }
        }
        drop(_decode_guard);
        send_response_ex(
            s,
            200,
            "OK",
            "image/png",
            &arc,
            "public, max-age=86400",
            head_only,
        );
    } else {
        drop(_decode_guard);
        send_json(s, 404, "{\"error\":\"asset not found\"}");
    }
}

fn ensure_bg_scene_loaded(rt: &JukeboxRuntime) -> Option<Arc<Vec<u8>>> {
    if let Some(cached) = rt
        .shared
        .lock()
        .ok()
        .and_then(|g| g.bg_scene_json.clone())
    {
        return Some(cached);
    }

    let _decode_guard = DECODE_LOCK.lock();
    if let Some(cached) = rt
        .shared
        .lock()
        .ok()
        .and_then(|g| g.bg_scene_json.clone())
    {
        return Some(cached);
    }

    let bg = load_bg_scene(&rt.cfg.game_dir)?;
    let arc = Arc::new(bg.json);
    if let Ok(mut guard) = rt.shared.lock() {
        guard.bg_scene_json = Some(Arc::clone(&arc));
        guard.bg_dds_allowlist = bg.dds_allowlist;
    }
    Some(arc)
}

fn handle_raw_dds(s: SOCKET, rt: &JukeboxRuntime, raw_key: &str, head_only: bool) {
    let key = raw_key.strip_suffix(".dds").unwrap_or(raw_key);
    if !is_safe_dds_stem(key) {
        send_json(s, 404, "{\"error\":\"invalid dds\"}");
        return;
    }

    let (mut allowlisted, scene_loaded) = rt
        .shared
        .lock()
        .ok()
        .map(|g| (g.bg_dds_allowlist.get(key).cloned(), g.bg_scene_json.is_some()))
        .unwrap_or((None, false));
    if allowlisted.is_none() && !scene_loaded {
        let _ = ensure_bg_scene_loaded(rt);
        allowlisted = rt
            .shared
            .lock()
            .ok()
            .and_then(|g| g.bg_dds_allowlist.get(key).cloned());
    }
    let Some(path) = allowlisted.or_else(|| resolve_bg_dds_path(&rt.cfg.game_dir, key)) else {
        send_json(s, 404, "{\"error\":\"dds not found\"}");
        return;
    };

    let Ok(mut f) = fs::File::open(&path) else {
        send_json(s, 404, "{\"error\":\"dds open failed\"}");
        return;
    };
    let file_len = f.metadata().ok().map(|m| m.len()).unwrap_or(0);
    if file_len == 0 {
        send_json(s, 404, "{\"error\":\"empty dds\"}");
        return;
    }

    let hdr = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n\
         X-Content-Type-Options: nosniff\r\nCache-Control: public, max-age=86400\r\nConnection: close\r\n\r\n",
        file_len
    );
    if !send_all(s, hdr.as_bytes()) || head_only {
        return;
    }

    let mut buf = vec![0u8; 65536];
    loop {
        if rt.stop_flag.load(Ordering::Acquire) {
            break;
        }
        match f.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if !send_all(s, &buf[..n]) {
                    break;
                }
            }
        }
    }
}

fn handle_bg_scene(s: SOCKET, rt: &JukeboxRuntime, head_only: bool) {
    if let Some(arc) = ensure_bg_scene_loaded(rt) {
        send_response_ex(
            s,
            200,
            "OK",
            "application/json; charset=utf-8",
            &arc,
            "public, max-age=3600",
            head_only,
        );
    } else {
        send_json(s, 404, "{\"error\":\"background scene not found\"}");
    }
}

const HTTP_POOL_WORKERS: usize = 4;
const MAX_QUEUED_CONNS: usize = 64;

fn is_same_origin_post(host: Option<&str>, origin: Option<&str>, sec_fetch_site: Option<&str>) -> bool {
    if let Some(sfs) = sec_fetch_site {
        if !sfs.eq_ignore_ascii_case("same-origin") && !sfs.eq_ignore_ascii_case("none") {
            return false;
        }
    }
    if let Some(orig) = origin {
        if orig.eq_ignore_ascii_case("null") {
            return false;
        }
        let rest = if orig.len() >= 7 && orig[..7].eq_ignore_ascii_case("http://") {
            &orig[7..]
        } else if orig.len() >= 8 && orig[..8].eq_ignore_ascii_case("https://") {
            &orig[8..]
        } else {
            return false;
        };
        let authority = rest.split('/').next().unwrap_or("");
        return host
            .map(|h| authority.eq_ignore_ascii_case(h))
            .unwrap_or(false);
    }
    true
}

fn handle_client(client: SOCKET, rt: &JukeboxRuntime) {
    let rcv_timeout_ms: u32 = 4000;
    let snd_timeout_ms: u32 = 2000;
    unsafe {
        setsockopt(client, SOL_SOCKET, SO_RCVTIMEO, &rcv_timeout_ms as *const u32 as *const u8, 4);
        setsockopt(client, SOL_SOCKET, SO_SNDTIMEO, &snd_timeout_ms as *const u32 as *const u8, 4);
    }

    let mut req_buf = vec![0u8; 16384];
    let mut total = 0usize;
    let mut hdr_end: Option<usize> = None;
    let mut content_len = 0usize;
    let start_tick = unsafe { GetTickCount() };

    while total < req_buf.len() {
        if rt.stop_flag.load(Ordering::Acquire) {
            break;
        }
        let mut rfds = FD_SET {
            fd_count: 1,
            fd_array: [0; 64],
        };
        rfds.fd_array[0] = client;
        let tv = TIMEVAL { tv_sec: 0, tv_usec: 150_000 };
        let ready = unsafe {
            select(
                0,
                &mut rfds,
                core::ptr::null_mut(),
                core::ptr::null_mut(),
                &tv,
            )
        };
        if ready < 0 || rt.stop_flag.load(Ordering::Acquire) {
            break;
        }
        if ready == 0 {
            if unsafe { GetTickCount() }.wrapping_sub(start_tick) >= rcv_timeout_ms {
                break;
            }
            continue;
        }
        let n = unsafe { recv(client, req_buf.as_mut_ptr().add(total), (req_buf.len() - total) as i32, 0) };
        if n <= 0 {
            break;
        }
        total += n as usize;
        if hdr_end.is_none() {
            if let Some(pos) = req_buf[..total].windows(4).position(|w| w == b"\r\n\r\n") {
                hdr_end = Some(pos + 4);
                let hdr_str = String::from_utf8_lossy(&req_buf[..pos]);
                for line in hdr_str.lines() {
                    if let Some((k, v)) = line.split_once(':') {
                        if k.trim().eq_ignore_ascii_case("content-length") {
                            content_len = v.trim().parse::<usize>().unwrap_or(0).min(8192);
                            break;
                        }
                    }
                }
            }
        }
        if let Some(he) = hdr_end {
            if total >= he + content_len {
                break;
            }
        }
    }

    let Some(he) = hdr_end else {
        unsafe { closesocket(client) };
        return;
    };

    let hdr_block = String::from_utf8_lossy(&req_buf[..he]);
    let mut hdr_lines = hdr_block.lines();
    let req_line = hdr_lines.next().unwrap_or("").to_owned();
    let mut req_host: Option<String> = None;
    let mut req_origin: Option<String> = None;
    let mut req_sec_fetch_site: Option<String> = None;
    for line in hdr_lines {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim();
            let val = v.trim();
            if key.eq_ignore_ascii_case("host") {
                req_host = Some(val.to_owned());
            } else if key.eq_ignore_ascii_case("origin") {
                req_origin = Some(val.to_owned());
            } else if key.eq_ignore_ascii_case("sec-fetch-site") {
                req_sec_fetch_site = Some(val.to_owned());
            }
        }
    }

    let mut parts = req_line.split_whitespace();
    let Some(method) = parts.next() else {
        unsafe { closesocket(client) };
        return;
    };
    let Some(raw_target) = parts.next() else {
        unsafe { closesocket(client) };
        return;
    };

    if method == "OPTIONS" {
        let opts = b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        send_all(client, opts);
        unsafe { closesocket(client) };
        return;
    }

    let (path, query) = match raw_target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (raw_target, ""),
    };

    if method == "GET" || method == "HEAD" {
        let head_only = method == "HEAD";
        match path {
            "/" | "/index.html" => {
                send_themed_html(client, rt, ASSET_INDEX_HTML, head_only);
            }
            "/qr" | "/qr.html" => {
                send_themed_html(client, rt, ASSET_QR_HTML, head_only);
            }
            "/styles.css" => {
                send_response_ex(client, 200, "OK", "text/css; charset=utf-8", ASSET_STYLES_CSS, "no-cache", head_only);
            }
            "/app.js" => {
                send_response_ex(client, 200, "OK", "application/javascript; charset=utf-8", ASSET_APP_JS, "no-cache", head_only);
            }
            "/backdrop.js" => {
                send_response_ex(client, 200, "OK", "application/javascript; charset=utf-8", ASSET_BACKDROP_JS, "no-cache", head_only);
            }
            "/api/aliases" => handle_aliases(client, rt, head_only),
            "/api/info" => handle_info(client, rt, head_only),
            "/api/bg-scene" => handle_bg_scene(client, rt, head_only),
            "/api/qr.svg" => {
                let mut custom_url: Option<String> = None;
                for pair in query.split('&') {
                    if let Some(val) = pair.strip_prefix("url=") {
                        custom_url = Some(url_decode(val));
                        break;
                    }
                }
                let target_url = if let Some(u) = custom_url {
                    if u.len() > 128 || (!u.starts_with("http://") && !u.starts_with("https://")) {
                        send_json(client, 400, "{\"error\":\"invalid qr url\"}");
                        unsafe { closesocket(client) };
                        return;
                    }
                    u
                } else {
                    let ip = rt
                        .shared
                        .lock()
                        .ok()
                        .and_then(|g| g.lan_ips.first().cloned())
                        .unwrap_or_else(|| String::from("127.0.0.1"));
                    format!("http://{}:{}/", ip, rt.cfg.port)
                };
                let svg = qr_to_svg(&target_url);
                send_response_ex(client, 200, "OK", "image/svg+xml; charset=utf-8", svg.as_bytes(), "no-store", head_only);
            }
            "/api/songs" => {
                let songs_json = rt.shared.lock().ok().and_then(|guard| {
                    if guard.db.json_buf.is_empty() {
                        None
                    } else {
                        Some(Arc::clone(&guard.db.json_buf))
                    }
                });
                if let Some(bytes) = songs_json {
                    send_response_ex(
                        client,
                        200,
                        "OK",
                        "application/json; charset=utf-8",
                        &bytes,
                        "no-cache",
                        head_only,
                    );
                } else {
                    send_json(client, 500, "{\"error\":\"empty catalog\"}");
                }
            }
            "/api/status" => handle_status(client, rt, head_only),
            _ if path.starts_with("/api/jacket/") => {
                let id_str = &path["/api/jacket/".len()..];
                let mid = id_str.parse::<i32>().unwrap_or(-1);
                let jpath = rt
                    .shared
                    .lock()
                    .ok()
                    .and_then(|g| g.db.find(mid).and_then(|s| s.jacket_path.clone()));
                if let Some(p) = jpath {
                    let bmp_opt = {
                        let _decode_guard = DECODE_LOCK.lock();
                        decode_jacket_bmp150(&p)
                    };
                    if let Some(bmp) = bmp_opt {
                        send_response_ex(client, 200, "OK", "image/bmp", &bmp, "public, max-age=86400", head_only);
                    } else {
                        send_json(client, 404, "{\"error\":\"jacket decode failed\"}");
                    }
                } else {
                    send_json(client, 404, "{\"error\":\"jacket not found\"}");
                }
            }
            _ if path.starts_with("/api/asset/") => {
                let key = url_decode(&path["/api/asset/".len()..]);
                handle_ui_asset(client, rt, &key, head_only);
            }
            _ if path.starts_with("/api/dds/") => {
                let key = url_decode(&path["/api/dds/".len()..]);
                handle_raw_dds(client, rt, &key, head_only);
            }
            _ => send_json(client, 404, "{\"error\":\"not found\"}"),
        }
    } else if method == "POST" {
        if !is_same_origin_post(
            req_host.as_deref(),
            req_origin.as_deref(),
            req_sec_fetch_site.as_deref(),
        ) {
            send_json(client, 403, "{\"ok\":false,\"message\":\"forbidden cross-origin request\"}");
            unsafe { closesocket(client) };
            return;
        }
        let body = String::from_utf8_lossy(&req_buf[he..total]);
        match path {
            "/api/request" => handle_request_jump(client, rt, &body),
            "/api/ui-style" => handle_set_ui_style(client, rt, &body),
            "/api/reload" => {
                let Ok(_reload_guard) = rt.reload_lock.try_lock() else {
                    send_json(client, 429, "{\"ok\":false,\"message\":\"reload already in progress\"}");
                    unsafe { closesocket(client) };
                    return;
                };
                let now = unsafe { GetTickCount() };
                let last = rt.last_reload_ms.load(Ordering::Acquire);
                if last != 0 && now.wrapping_sub(last) < 5000 {
                    send_json(client, 429, "{\"ok\":false,\"message\":\"reload too frequent\"}");
                    unsafe { closesocket(client) };
                    return;
                }
                rt.last_reload_ms.store(now, Ordering::Release);
                let new_db = MusicDb::load(&rt.cfg.game_dir);
                let cnt = new_db.songs.len();
                if let Ok(mut guard) = rt.shared.lock() {
                    guard.db = new_db;
                    guard.asset_cache.remove("logo-current");
                }
                let resp = format!("{{\"ok\":true,\"count\":{}}}", cnt);
                send_json(client, 200, &resp);
            }
            _ => send_json(client, 404, "{\"error\":\"not found\"}"),
        }
    } else {
        send_json(client, 405, "{\"error\":\"method not allowed\"}");
    }

    unsafe { closesocket(client) };
}

pub fn run_http_server(rt: &'static JukeboxRuntime) {
    if rt.cfg.boot_delay_ms > 0 {
        let mut waited = 0u32;
        while waited < rt.cfg.boot_delay_ms {
            if rt.stop_flag.load(Ordering::Acquire) {
                return;
            }
            let step = (rt.cfg.boot_delay_ms - waited).min(50);
            unsafe { crate::win32::Sleep(step) };
            waited += step;
        }
    }

    let mut wsa: WSADATA = unsafe { core::mem::zeroed() };
    if unsafe { WSAStartup(0x0202, &mut wsa) } != 0 {
        return;
    }

    let ips = detect_lan_ips(&rt.cfg.override_ip);
    let primary_ip = ips.first().cloned().unwrap_or_else(|| String::from("127.0.0.1"));
    let db = MusicDb::load(&rt.cfg.game_dir);
    let song_count = db.songs.len();
    if let Ok(mut guard) = rt.shared.lock() {
        guard.lan_ips = ips;
        guard.db = db;
    }

    let srv = unsafe { WSASocketA(AF_INET, SOCK_STREAM, IPPROTO_TCP, core::ptr::null_mut(), 0, 0) };
    if srv != INVALID_SOCKET {
        unsafe {
            let opt: i32 = 1;
            setsockopt(srv, SOL_SOCKET, SO_REUSEADDR, &opt as *const i32 as *const u8, 4);

            let mut addr = SOCKADDR_IN::default();
            addr.sin_family = AF_INET as i16;
            addr.sin_addr.s_addr = htonl(0);
            addr.sin_port = htons(rt.cfg.port);

            let mut bound = false;
            for attempt in 0..6 {
                if rt.stop_flag.load(Ordering::Acquire) {
                    break;
                }
                if bind(srv, &addr, core::mem::size_of::<SOCKADDR_IN>() as i32) != SOCKET_ERROR {
                    bound = true;
                    break;
                }
                if attempt < 5 {
                    crate::win32::Sleep(100);
                }
            }

            if bound && listen(srv, 32) != SOCKET_ERROR {
                let primary_url = format!("http://{}:{}/", primary_ip, rt.cfg.port);
                print_console_qr(&primary_url, song_count);

                let pool_state = Arc::new((Mutex::new((VecDeque::<SOCKET>::new(), false)), Condvar::new()));
                let mut workers = Vec::with_capacity(HTTP_POOL_WORKERS);
                for _ in 0..HTTP_POOL_WORKERS {
                    let ps = Arc::clone(&pool_state);
                    if let Ok(handle) = std::thread::Builder::new()
                        .stack_size(512 * 1024)
                        .spawn(move || {
                            SetThreadPriority(
                                GetCurrentThread(),
                                THREAD_PRIORITY_BELOW_NORMAL,
                            );
                            loop {
                                let cli = {
                                    let (lock, cvar) = &*ps;
                                    let mut guard = match lock.lock() {
                                        Ok(g) => g,
                                        Err(e) => e.into_inner(),
                                    };
                                    loop {
                                        if let Some(sock) = guard.0.pop_front() {
                                            break Some(sock);
                                        }
                                        if guard.1 {
                                            break None;
                                        }
                                        guard = match cvar.wait(guard) {
                                            Ok(g) => g,
                                            Err(e) => e.into_inner(),
                                        };
                                    }
                                };
                                match cli {
                                    Some(sock) => {
                                        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                            handle_client(sock, rt);
                                        }));
                                    }
                                    None => break,
                                }
                            }
                        })
                    {
                        workers.push(handle);
                    }
                }

                while !rt.stop_flag.load(Ordering::Acquire) {
                    let mut rfds = FD_SET {
                        fd_count: 1,
                        fd_array: [0; 64],
                    };
                    rfds.fd_array[0] = srv;
                    let tv = TIMEVAL { tv_sec: 0, tv_usec: 100_000 };
                    let r = select(0, &mut rfds, core::ptr::null_mut(), core::ptr::null_mut(), &tv);
                    if r > 0 {
                        let cli = accept(srv, core::ptr::null_mut(), core::ptr::null_mut());
                        if cli != INVALID_SOCKET {
                            if workers.is_empty() {
                                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                    handle_client(cli, rt);
                                }));
                            } else {
                                let (lock, cvar) = &*pool_state;
                                let accepted = if let Ok(mut guard) = lock.lock() {
                                    if !guard.1 && guard.0.len() < MAX_QUEUED_CONNS {
                                        guard.0.push_back(cli);
                                        cvar.notify_one();
                                        true
                                    } else {
                                        false
                                    }
                                } else {
                                    false
                                };
                                if !accepted {
                                    closesocket(cli);
                                }
                            }
                        }
                    }
                }

                {
                    let (lock, cvar) = &*pool_state;
                    let mut guard = match lock.lock() {
                        Ok(g) => g,
                        Err(e) => e.into_inner(),
                    };
                    guard.1 = true;
                    while let Some(sock) = guard.0.pop_front() {
                        closesocket(sock);
                    }
                    cvar.notify_all();
                }
                for handle in workers {
                    let _ = handle.join();
                }
            }
            closesocket(srv);
        }
    }

    unsafe { WSACleanup() };
}

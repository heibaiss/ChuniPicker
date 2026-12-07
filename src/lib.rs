mod chumod;
mod dds;
mod hook;
mod http_server;
mod music_db;
mod net_ip;
mod png;
mod qr;
mod srd;
mod state;
mod win32;

use chumod::{ApiHelper, ChuModAPI, ChuModConfigOverrides, ChuModInfo};
use core::ffi::{c_char, c_void};
use std::ffi::CStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use win32::{
    to_wide_null, CloseHandle, CreateThread, DisableThreadLibraryCalls, GetEnvironmentVariableA,
    GetModuleFileNameW, GetModuleHandleA, GetModuleHandleExW, GetPrivateProfileIntW,
    GetPrivateProfileStringW, SetThreadPriority, Sleep, WaitForSingleObject, BOOL,
    DLL_PROCESS_ATTACH, DLL_PROCESS_DETACH, DWORD, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
    GET_MODULE_HANDLE_EX_FLAG_PIN, HMODULE, THREAD_PRIORITY_BELOW_NORMAL,
};

const MOD_NAME: &[u8] = b"ChuniPicker\0";
const MOD_VERSION: &[u8] = concat!(env!("CARGO_PKG_VERSION"), "\0").as_bytes();
const MIN_LOADER_VERSION: &[u8] = b"1.0.0\0";

static DLL_HINST: AtomicPtr<c_void> = AtomicPtr::new(core::ptr::null_mut());
static SRV_THREAD: AtomicPtr<c_void> = AtomicPtr::new(core::ptr::null_mut());
static STOP_REQUESTED: AtomicBool = AtomicBool::new(false);
static CHUMOD_MANAGED: AtomicBool = AtomicBool::new(false);
static STARTED: AtomicBool = AtomicBool::new(false);

fn dir_name_is_mods(p: &Path) -> bool {
    p.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("mods"))
}

pub fn resolve_game_dir_from_paths(
    exe_path: Option<&Path>,
    dll_path: Option<&Path>,
) -> (PathBuf, PathBuf) {
    let dll_dir = dll_path
        .and_then(|p| p.parent())
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .or_else(|| {
            exe_path
                .and_then(|p| p.parent())
                .filter(|p| !p.as_os_str().is_empty())
                .map(Path::to_path_buf)
        })
        .unwrap_or_else(|| PathBuf::from("."));

    let exe_dir = exe_path
        .and_then(|p| p.parent())
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf);

    let game_dir = if let Some(ed) = exe_dir {
        ed
    } else if dir_name_is_mods(&dll_dir) {
        dll_dir
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| dll_dir.clone())
    } else {
        dll_dir.clone()
    };

    (game_dir, dll_dir)
}

fn module_path(hmod: HMODULE) -> Option<PathBuf> {
    let mut mod_buf = [0u16; 520];
    let len = unsafe { GetModuleFileNameW(hmod, mod_buf.as_mut_ptr(), mod_buf.len() as u32) } as usize;
    if len == 0 || len >= mod_buf.len() {
        return None;
    }
    Some(PathBuf::from(String::from_utf16_lossy(&mod_buf[..len])))
}

fn resolve_dirs(dll_hinst: HMODULE, game_module_hint: Option<&str>) -> (PathBuf, PathBuf) {
    let dll_p = if dll_hinst.is_null() {
        None
    } else {
        module_path(dll_hinst)
    };
    let hint_p = game_module_hint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.parent().is_some_and(|par| !par.as_os_str().is_empty()));
    let exe_p = hint_p.or_else(|| module_path(core::ptr::null_mut()));
    resolve_game_dir_from_paths(exe_p.as_deref(), dll_p.as_deref())
}

fn find_ini_file(game_dir: &Path, dll_dir: &Path, loader_name: &'static str) -> (PathBuf, &'static str) {
    let mod_cfg_dir = game_dir.join("mods").join("config");
    let candidates = [
        (dll_dir.join("ChuniPicker.ini"), "ChuniPicker"),
        (mod_cfg_dir.join("ChuniPicker.ini"), "ChuniPicker"),
        (game_dir.join("ChuniPicker.ini"), "ChuniPicker"),
        (dll_dir.join("chuni_jukebox.ini"), "jukebox"),
        (game_dir.join("chuni_jukebox.ini"), "jukebox"),
    ];
    for (path, sec) in candidates {
        if path.is_file() {
            return (path, sec);
        }
    }
    if loader_name == "applechu" && mod_cfg_dir.is_dir() {
        (mod_cfg_dir.join("ChuniPicker.ini"), "ChuniPicker")
    } else {
        (dll_dir.join("ChuniPicker.ini"), "ChuniPicker")
    }
}

fn load_config(
    dll_hinst: HMODULE,
    game_module_hint: Option<&str>,
    overrides: &ChuModConfigOverrides,
    loader_name: &'static str,
) -> state::Config {
    let (game_dir, dll_dir) = resolve_dirs(dll_hinst, game_module_hint);
    let (ini_path, section) = find_ini_file(&game_dir, &dll_dir, loader_name);
    let ini_path_w = to_wide_null(&ini_path.to_string_lossy());
    let sec_w = to_wide_null(section);

    let default_port = 18080;
    let raw_port = unsafe {
        GetPrivateProfileIntW(
            sec_w.as_ptr(),
            to_wide_null("port").as_ptr(),
            default_port,
            ini_path_w.as_ptr(),
        )
    };
    let ini_port = if (1..=65535).contains(&raw_port) {
        raw_port as u16
    } else {
        18080
    };
    let port = overrides.port.unwrap_or(ini_port);

    let default_delay: i32 = if loader_name == "applechu" { 500 } else { 2500 };
    let ini_delay = unsafe {
        GetPrivateProfileIntW(
            sec_w.as_ptr(),
            to_wide_null("boot_delay_ms").as_ptr(),
            default_delay,
            ini_path_w.as_ptr(),
        )
    };
    let boot_delay = overrides.boot_delay_ms.unwrap_or(ini_delay);

    let mut wip = [0u16; 64];
    let def_w = to_wide_null("");
    let ip_len = unsafe {
        GetPrivateProfileStringW(
            sec_w.as_ptr(),
            to_wide_null("ip").as_ptr(),
            def_w.as_ptr(),
            wip.as_mut_ptr(),
            64,
            ini_path_w.as_ptr(),
        )
    } as usize;
    let ini_ip = String::from_utf16_lossy(&wip[..ip_len]).trim().to_owned();
    let override_ip = overrides.override_ip.clone().unwrap_or(ini_ip);

    let mut wstyle = [0u16; 32];
    let def_style_w = to_wide_null("flat");
    let style_len = unsafe {
        GetPrivateProfileStringW(
            sec_w.as_ptr(),
            to_wide_null("ui_style").as_ptr(),
            def_style_w.as_ptr(),
            wstyle.as_mut_ptr(),
            32,
            ini_path_w.as_ptr(),
        )
    } as usize;
    let ui_style_str = String::from_utf16_lossy(&wstyle[..style_len]).trim().to_owned();
    let initial_ui_style_arcade = overrides
        .initial_ui_style_arcade
        .unwrap_or_else(|| ui_style_str.eq_ignore_ascii_case("arcade"));

    let mut env_buf = [0u8; 16];
    let no_delay = unsafe {
        (GetEnvironmentVariableA(b"CHUNIPICKER_NO_DELAY\0".as_ptr(), env_buf.as_mut_ptr(), 16) > 0
            && env_buf[0] == b'1')
            || (GetEnvironmentVariableA(b"CHUNI_JUKEBOX_NO_DELAY\0".as_ptr(), env_buf.as_mut_ptr(), 16) > 0
                && env_buf[0] == b'1')
    };
    let final_delay = if no_delay { 0 } else { boot_delay };

    state::Config {
        game_dir,
        dll_dir,
        port,
        boot_delay_ms: final_delay,
        override_ip,
        ini_path,
        ini_section: section.to_owned(),
        initial_ui_style_arcade,
        loader_name,
    }
}

fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        qr::emit_debug_str(&format!("[ChuniPicker PANIC] {}\n", info));
    }));
}

unsafe extern "system" fn standalone_bootstrap_thread(param: *mut c_void) -> DWORD {
    let dll_hinst = param as HMODULE;
    let (_, dll_dir) = resolve_dirs(dll_hinst, None);
    let wait_budget_ms: u32 = if dir_name_is_mods(&dll_dir) { 3000 } else { 400 };
    let mut waited = 0u32;
    while waited < wait_budget_ms {
        if STOP_REQUESTED.load(Ordering::Acquire) || CHUMOD_MANAGED.load(Ordering::Acquire) {
            return 0;
        }
        let step = (wait_budget_ms - waited).min(20);
        Sleep(step);
        waited += step;
    }

    if STOP_REQUESTED.load(Ordering::Acquire) || CHUMOD_MANAGED.load(Ordering::Acquire) {
        return 0;
    }
    if STARTED
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return 0;
    }

    // Pin DLL only when standalone-injected so AppleChu hot-reload can unload it cleanly.
    let mut pinned: HMODULE = core::ptr::null_mut();
    let _ = GetModuleHandleExW(
        GET_MODULE_HANDLE_EX_FLAG_PIN | GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
        standalone_bootstrap_thread as *const c_void,
        &mut pinned,
    );

    install_panic_hook();
    let _ = std::panic::catch_unwind(|| {
        let exe_base = GetModuleHandleA(core::ptr::null()) as usize;
        if exe_base == 0 {
            return;
        }
        let mut cfg = load_config(dll_hinst, None, &ChuModConfigOverrides::default(), "standalone");
        cfg.boot_delay_ms = cfg.boot_delay_ms.saturating_sub(waited);
        let rt = state::init_runtime(cfg);
        if STOP_REQUESTED.load(Ordering::Acquire) {
            rt.stop_flag.store(true, Ordering::Release);
            return;
        }
        let _ = hook::install_hook(exe_base);
        http_server::run_http_server(rt);
    });
    0
}

unsafe extern "system" fn chumod_server_thread(param: *mut c_void) -> DWORD {
    let rt = &*(param as *const state::JukeboxRuntime);
    let _ = std::panic::catch_unwind(|| {
        http_server::run_http_server(rt);
    });
    0
}

#[no_mangle]
pub extern "C" fn chumod_name() -> *const c_char {
    MOD_NAME.as_ptr().cast()
}

#[no_mangle]
pub extern "C" fn chumod_version() -> *const c_char {
    MOD_VERSION.as_ptr().cast()
}

#[no_mangle]
pub extern "C" fn chumod_min_loader_version() -> *const c_char {
    MIN_LOADER_VERSION.as_ptr().cast()
}

#[no_mangle]
pub unsafe extern "C" fn chumod_init(
    info: *const ChuModInfo,
    api: *const ChuModAPI,
) -> i32 {
    STOP_REQUESTED.store(false, Ordering::Release);
    CHUMOD_MANAGED.store(true, Ordering::Release);

    if info.is_null() {
        return -1;
    }
    let info_ref = &*info;
    if info_ref.api_version < 1 {
        return -1;
    }

    let api_helper = ApiHelper::new(api);
    if api_helper.is_none() {
        return -1;
    }
    let api_helper = api_helper.unwrap();

    // Stop and reap standalone bootstrap thread if DllMain spawned one first.
    let old_th = SRV_THREAD.swap(core::ptr::null_mut(), Ordering::AcqRel);
    if !old_th.is_null() {
        let _ = WaitForSingleObject(old_th, 1500);
        CloseHandle(old_th);
    }

    install_panic_hook();
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> i32 {
        let game_hint = if info_ref.game_module.is_null() {
            None
        } else {
            Some(
                CStr::from_ptr(info_ref.game_module)
                    .to_string_lossy()
                    .into_owned(),
            )
        };

        let dll_hinst = DLL_HINST.load(Ordering::Acquire) as HMODULE;
        let overrides = chumod::read_chumod_overrides(&api_helper);
        let cfg = load_config(dll_hinst, game_hint.as_deref(), &overrides, "applechu");

        api_helper.log_info(&format!(
            "ChuniPicker v{} initializing (AppleChu ABI v{}, game_dir={}, dll_dir={}, port={})",
            env!("CARGO_PKG_VERSION"),
            info_ref.api_version,
            cfg.game_dir.display(),
            cfg.dll_dir.display(),
            cfg.port
        ));

        let exe_base = if info_ref.game_base != 0 {
            info_ref.game_base
        } else {
            0
        };
        if exe_base != 0 {
            if hook::install_hook(exe_base) {
                if let Some(summary) = hook::resolved_summary() {
                    api_helper.log_info(&format!("PlaySelect vtable hook installed ({summary})"));
                } else {
                    api_helper.log_info("PlaySelect vtable hook installed");
                }
            } else {
                api_helper.log_warn(
                    "PlaySelect vtable hook skipped (executable offset mismatch or already guarded)",
                );
            }
        } else {
            api_helper.log_warn("game_base is 0; running HTTP server without PlaySelect hook");
        }

        if STARTED
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return 0;
        }

        let rt = state::init_runtime(cfg);
        rt.stop_flag.store(false, Ordering::Release);

        let th = CreateThread(
            core::ptr::null_mut(),
            0,
            chumod_server_thread,
            rt as *const state::JukeboxRuntime as *mut c_void,
            0,
            core::ptr::null_mut(),
        );
        if th.is_null() {
            api_helper.log_warn("Failed to create ChuniPicker HTTP server thread");
            return -1;
        }
        SetThreadPriority(th, THREAD_PRIORITY_BELOW_NORMAL);
        SRV_THREAD.store(th, Ordering::Release);
        0
    }));

    res.unwrap_or(-1)
}

#[no_mangle]
pub extern "C" fn chumod_on_ready() {}

#[no_mangle]
pub unsafe extern "C" fn chumod_shutdown() {
    STOP_REQUESTED.store(true, Ordering::Release);
    if let Some(rt) = state::runtime() {
        rt.stop_flag.store(true, Ordering::Release);
        rt.in_select.store(0, Ordering::Release);
        rt.signal_ack();
    }
    let th = SRV_THREAD.swap(core::ptr::null_mut(), Ordering::AcqRel);
    let mut joined = true;
    if !th.is_null() {
        let wait_rc = WaitForSingleObject(th, 3000);
        if wait_rc != win32::WAIT_OBJECT_0 {
            joined = false;
            // Pin the DLL if a worker did not exit in time so FreeLibrary cannot unmap active code.
            let mut pinned: HMODULE = core::ptr::null_mut();
            let _ = GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_PIN | GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
                chumod_shutdown as *const c_void,
                &mut pinned,
            );
        }
        CloseHandle(th);
    }
    hook::uninstall_hook();
    if joined {
        if let Some(rt) = state::runtime() {
            rt.close_ack_event();
        }
    }
}

#[no_mangle]
pub unsafe extern "system" fn DllMain(
    hinst_dll: HMODULE,
    fdw_reason: DWORD,
    lpv_reserved: *mut c_void,
) -> BOOL {
    match fdw_reason {
        DLL_PROCESS_ATTACH => {
            DLL_HINST.store(hinst_dll as *mut c_void, Ordering::Release);
            DisableThreadLibraryCalls(hinst_dll);
            let th = CreateThread(
                core::ptr::null_mut(),
                0,
                standalone_bootstrap_thread,
                hinst_dll as *mut c_void,
                0,
                core::ptr::null_mut(),
            );
            if !th.is_null() {
                SetThreadPriority(th, THREAD_PRIORITY_BELOW_NORMAL);
                SRV_THREAD.store(th, Ordering::Release);
            }
            1
        }
        DLL_PROCESS_DETACH => {
            STOP_REQUESTED.store(true, Ordering::Release);
            if let Some(rt) = state::runtime() {
                rt.stop_flag.store(true, Ordering::Release);
                rt.in_select.store(0, Ordering::Release);
                rt.signal_ack();
            }
            if !lpv_reserved.is_null() {
                return 1;
            }
            let th = SRV_THREAD.swap(core::ptr::null_mut(), Ordering::AcqRel);
            if !th.is_null() {
                CloseHandle(th);
            }
            hook::uninstall_hook();
            1
        }
        _ => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::music_db::MusicDb;
    use std::fs;
    use std::net::TcpStream;
    use std::io::{Read, Write};
    use std::sync::Mutex;

    static TEST_LOGS: Mutex<Vec<String>> = Mutex::new(Vec::new());

    unsafe extern "C" fn mock_log_info(msg: *const c_char) {
        if !msg.is_null() {
            if let Ok(mut g) = TEST_LOGS.lock() {
                g.push(CStr::from_ptr(msg).to_string_lossy().into_owned());
            }
        }
    }

    unsafe extern "C" fn mock_toml_section_exists(section: *const c_char) -> i32 {
        if section.is_null() {
            return 0;
        }
        let s = CStr::from_ptr(section).to_string_lossy();
        if s == "ChuniPicker" { 1 } else { 0 }
    }

    unsafe extern "C" fn mock_toml_get_int(
        section: *const c_char,
        key: *const c_char,
        default: i32,
    ) -> i32 {
        if section.is_null() || key.is_null() {
            return default;
        }
        let sec = CStr::from_ptr(section).to_string_lossy();
        let k = CStr::from_ptr(key).to_string_lossy();
        if sec == "ChuniPicker" && k == "port" {
            18189
        } else if sec == "ChuniPicker" && k == "boot_delay_ms" {
            0
        } else {
            default
        }
    }

    unsafe extern "C" fn mock_toml_get_string(
        section: *const c_char,
        key: *const c_char,
        buf: *mut c_char,
        buf_len: u32,
        default: *const c_char,
    ) -> i32 {
        let src = if !section.is_null()
            && !key.is_null()
            && CStr::from_ptr(section).to_string_lossy() == "ChuniPicker"
            && CStr::from_ptr(key).to_string_lossy() == "ui_style"
        {
            b"arcade\0".as_slice()
        } else if !default.is_null() {
            CStr::from_ptr(default).to_bytes_with_nul()
        } else {
            b"\0".as_slice()
        };
        if !buf.is_null() && buf_len > 0 {
            let n = src.len().min(buf_len as usize);
            core::ptr::copy_nonoverlapping(src.as_ptr(), buf as *mut u8, n);
            *buf.add(n - 1) = 0;
        }
        0
    }

    #[test]
    fn resolves_game_dir_under_applechu_mods_and_standalone() {
        let (g1, d1) = resolve_game_dir_from_paths(
            Some(Path::new(r"C:\Game\bin\chusanApp.exe")),
            Some(Path::new(r"C:\Game\bin\mods\ChuniPicker.dll")),
        );
        assert_eq!(g1, Path::new(r"C:\Game\bin"));
        assert_eq!(d1, Path::new(r"C:\Game\bin\mods"));

        let (g2, d2) = resolve_game_dir_from_paths(
            None,
            Some(Path::new(r"C:\Game\bin\mods\ChuniPicker.dll")),
        );
        assert_eq!(g2, Path::new(r"C:\Game\bin"));
        assert_eq!(d2, Path::new(r"C:\Game\bin\mods"));

        let (g3, d3) = resolve_game_dir_from_paths(
            Some(Path::new(r"C:\Game\bin\chusanApp.exe")),
            Some(Path::new(r"C:\Game\bin\ChuniPicker.dll")),
        );
        assert_eq!(g3, Path::new(r"C:\Game\bin"));
        assert_eq!(d3, Path::new(r"C:\Game\bin"));
    }

    #[test]
    fn chumod_exports_and_music_db_from_mods_dir_work() {
        unsafe {
            assert_eq!(CStr::from_ptr(chumod_name()).to_str().unwrap(), "ChuniPicker");
            assert_eq!(
                CStr::from_ptr(chumod_version()).to_str().unwrap(),
                env!("CARGO_PKG_VERSION")
            );
            assert_eq!(
                CStr::from_ptr(chumod_min_loader_version()).to_str().unwrap(),
                "1.0.0"
            );
        }

        let tmp = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("test_tmp_applechu");
        let _ = fs::remove_dir_all(&tmp);
        let a000_dir = tmp.join("data").join("A000").join("music").join("music0018");
        let opt_dir = tmp.join("bin").join("option").join("A001").join("music").join("music0196");
        fs::create_dir_all(&a000_dir).unwrap();
        fs::create_dir_all(&opt_dir).unwrap();
        fs::write(
            a000_dir.join("Music.xml"),
            "<MusicData><name><id>18</id><str>Senbon</str></name></MusicData>",
        )
        .unwrap();
        fs::write(
            opt_dir.join("Music.xml"),
            "<MusicData><name><id>196</id><str>FREEDOM DiVE</str></name></MusicData>",
        )
        .unwrap();

        let (game_dir, _) = resolve_game_dir_from_paths(
            Some(&tmp.join("bin").join("chusanApp.exe")),
            Some(&tmp.join("bin").join("mods").join("ChuniPicker.dll")),
        );
        let db = MusicDb::load(&game_dir);
        assert_eq!(db.songs.len(), 2);
        assert_eq!(db.find(18).unwrap().title, "Senbon");
        assert_eq!(db.find(196).unwrap().title, "FREEDOM DiVE");
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn applechu_lifecycle_init_http_and_shutdown() {
        let mut api: ChuModAPI = unsafe { core::mem::zeroed() };
        api.struct_size = core::mem::size_of::<ChuModAPI>() as u32;
        api.log_info = Some(mock_log_info);
        api.toml_section_exists = Some(mock_toml_section_exists);
        api.toml_get_int = Some(mock_toml_get_int);
        api.toml_get_string = Some(mock_toml_get_string);

        let info = ChuModInfo {
            api_version: chumod::CHUMOD_API_VERSION,
            loader_version: b"1.0.0\0".as_ptr().cast(),
            game_module: b"chusanApp.exe\0".as_ptr().cast(),
            game_base: 0,
            game_size: 0,
            text_base: 0,
            text_size: 0,
            rdata_base: 0,
            rdata_size: 0,
        };

        let rc = unsafe { chumod_init(&info, &api) };
        assert_eq!(rc, 0);
        chumod_on_ready();

        let mut status_resp = String::new();
        for _ in 0..30 {
            if let Ok(mut stream) = TcpStream::connect("127.0.0.1:18189") {
                stream
                    .write_all(b"GET /api/status HTTP/1.1\r\nHost: 127.0.0.1:18189\r\nConnection: close\r\n\r\n")
                    .unwrap();
                let mut raw = String::new();
                stream.read_to_string(&mut raw).unwrap();
                status_resp = raw;
                break;
            }
            unsafe { Sleep(50) };
        }
        assert!(status_resp.contains("\"loader\":\"applechu\""), "resp={status_resp}");
        assert!(
            status_resp.contains("\"hook_installed\":false"),
            "resp={status_resp}"
        );

        unsafe { chumod_shutdown() };
        assert!(
            TcpStream::connect("127.0.0.1:18189").is_err(),
            "HTTP port 18189 should close on chumod_shutdown"
        );
        let logs = TEST_LOGS.lock().unwrap();
        assert!(logs.iter().any(|l| l.contains("AppleChu ABI v4")));
    }
}

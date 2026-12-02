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

use core::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use win32::{
    to_wide_null, DisableThreadLibraryCalls, GetEnvironmentVariableA, GetModuleFileNameW,
    GetModuleHandleA, GetModuleHandleExW, GetPrivateProfileIntW, GetPrivateProfileStringW, BOOL,
    DLL_PROCESS_ATTACH, DLL_PROCESS_DETACH, DWORD, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
    GET_MODULE_HANDLE_EX_FLAG_PIN, HMODULE,
};

static SRV_THREAD: AtomicPtr<c_void> = AtomicPtr::new(core::ptr::null_mut());
static STOP_REQUESTED: AtomicBool = AtomicBool::new(false);

fn load_config(dll_hinst: HMODULE) -> state::Config {
    // Use DLL directory (fell back to host EXE directory) so config, data, and options resolve reliably
    let mut mod_buf = [0u16; 260];
    let mut len = unsafe { GetModuleFileNameW(dll_hinst, mod_buf.as_mut_ptr(), 260) } as usize;
    if len == 0 {
        len = unsafe {
            GetModuleFileNameW(core::ptr::null_mut(), mod_buf.as_mut_ptr(), 260)
        } as usize;
    }
    let full = String::from_utf16_lossy(&mod_buf[..len]);
    let exe_dir = PathBuf::from(&full)
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));

    let primary_ini = exe_dir.join("ChuniPicker.ini");
    let legacy_ini = exe_dir.join("chuni_jukebox.ini");
    let (ini_path, section) = if primary_ini.is_file() || !legacy_ini.is_file() {
        (primary_ini, "ChuniPicker")
    } else {
        (legacy_ini, "jukebox")
    };
    let ini_path_w = to_wide_null(&ini_path.to_string_lossy());
    let sec_w = to_wide_null(section);

    let raw_port = unsafe {
        GetPrivateProfileIntW(sec_w.as_ptr(), to_wide_null("port").as_ptr(), 18080, ini_path_w.as_ptr())
    };
    let port = if (1..=65535).contains(&raw_port) {
        raw_port as u16
    } else {
        18080
    };

    let boot_delay = unsafe {
        GetPrivateProfileIntW(
            sec_w.as_ptr(),
            to_wide_null("boot_delay_ms").as_ptr(),
            2500,
            ini_path_w.as_ptr(),
        )
    };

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
    let override_ip = String::from_utf16_lossy(&wip[..ip_len]).trim().to_owned();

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
    let initial_ui_style_arcade = ui_style_str.eq_ignore_ascii_case("arcade");

    let mut env_buf = [0u8; 16];
    let no_delay = unsafe {
        (GetEnvironmentVariableA(b"CHUNIPICKER_NO_DELAY\0".as_ptr(), env_buf.as_mut_ptr(), 16) > 0
            && env_buf[0] == b'1')
            || (GetEnvironmentVariableA(b"CHUNI_JUKEBOX_NO_DELAY\0".as_ptr(), env_buf.as_mut_ptr(), 16) > 0
                && env_buf[0] == b'1')
    };
    let final_delay = if no_delay { 0 } else { boot_delay };

    state::Config {
        exe_dir,
        port,
        boot_delay_ms: final_delay,
        override_ip,
        ini_path,
        ini_section: section.to_owned(),
        initial_ui_style_arcade,
    }
}

unsafe extern "system" fn server_entry(param: *mut c_void) -> DWORD {
    if STOP_REQUESTED.load(Ordering::Acquire) {
        return 0;
    }

    // Pin the DLL in memory so a dynamic FreeLibrary cannot unmap code pages while threads run.
    let mut pinned: HMODULE = core::ptr::null_mut();
    let _ = GetModuleHandleExW(
        GET_MODULE_HANDLE_EX_FLAG_PIN | GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
        server_entry as *const c_void,
        &mut pinned,
    );

    std::panic::set_hook(Box::new(|info| {
        qr::emit_debug_str(&format!("[ChuniPicker PANIC] {}\n", info));
    }));
    let _ = std::panic::catch_unwind(|| {
        let dll_hinst = param as HMODULE;
        let exe_base = GetModuleHandleA(core::ptr::null()) as usize;
        if exe_base == 0 {
            return;
        }
        let cfg = load_config(dll_hinst);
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

#[no_mangle]
pub unsafe extern "system" fn DllMain(
    hinst_dll: HMODULE,
    fdw_reason: DWORD,
    lpv_reserved: *mut c_void,
) -> BOOL {
    match fdw_reason {
        DLL_PROCESS_ATTACH => {
            DisableThreadLibraryCalls(hinst_dll);
            let th = win32::CreateThread(
                core::ptr::null_mut(),
                0,
                server_entry,
                hinst_dll as *mut c_void,
                0,
                core::ptr::null_mut(),
            );
            if !th.is_null() {
                win32::SetThreadPriority(th, win32::THREAD_PRIORITY_BELOW_NORMAL);
                SRV_THREAD.store(th, Ordering::Release);
            }
            1
        }
        DLL_PROCESS_DETACH => {
            STOP_REQUESTED.store(true, Ordering::Release);
            if let Some(rt) = state::runtime() {
                rt.stop_flag.store(true, Ordering::Release);
            }
            if !lpv_reserved.is_null() {
                return 1;
            }
            hook::uninstall_hook();
            let th = SRV_THREAD.swap(core::ptr::null_mut(), Ordering::AcqRel);
            if !th.is_null() {
                win32::CloseHandle(th);
            }
            1
        }
        _ => 1,
    }
}

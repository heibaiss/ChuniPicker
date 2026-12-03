use core::ffi::{c_char, c_void};
use core::mem::offset_of;
use std::ffi::CStr;

#[allow(dead_code)]
pub const CHUMOD_API_VERSION: u32 = 4;

#[repr(C)]
pub struct ChuModInfo {
    pub api_version: u32,
    pub loader_version: *const c_char,
    pub game_module: *const c_char,
    pub game_base: usize,
    pub game_size: u32,
    pub text_base: usize,
    pub text_size: u32,
    pub rdata_base: usize,
    pub rdata_size: u32,
}

pub type ChuModPresentCallback = unsafe extern "C" fn(device: *mut c_void);
pub type ChuModResetCallback = unsafe extern "C" fn(device: *mut c_void, phase: u32);

#[repr(C)]
pub struct ChuModAPI {
    pub struct_size: u32,

    pub log: Option<unsafe extern "C" fn(*const c_char, ...)>,

    pub aob_scan: Option<unsafe extern "C" fn(usize, u32, *const u8, *const c_char) -> usize>,
    pub mem_read: Option<unsafe extern "C" fn(usize, *mut c_void, u32) -> i32>,
    pub mem_write: Option<unsafe extern "C" fn(usize, *const c_void, u32) -> i32>,
    pub mem_fill: Option<unsafe extern "C" fn(usize, u8, u32) -> i32>,

    pub hook_create:
        Option<unsafe extern "C" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> i32>,
    pub hook_enable: Option<unsafe extern "C" fn(*mut c_void) -> i32>,
    pub hook_disable: Option<unsafe extern "C" fn(*mut c_void) -> i32>,
    pub hook_remove: Option<unsafe extern "C" fn(*mut c_void) -> i32>,

    pub register_service: Option<unsafe extern "C" fn(*const c_char, *mut c_void) -> i32>,
    pub get_service: Option<unsafe extern "C" fn(*const c_char) -> *mut c_void>,
    pub publish: Option<unsafe extern "C" fn(*const c_char, *mut c_void, u32) -> i32>,
    pub subscribe: Option<
        unsafe extern "C" fn(
            *const c_char,
            Option<unsafe extern "C" fn(*const c_char, *mut c_void, u32)>,
        ) -> i32,
    >,

    pub rtti_find_vtable: Option<unsafe extern "C" fn(*const c_char) -> usize>,

    pub config_get_int: Option<unsafe extern "C" fn(*const c_char, i32) -> i32>,
    pub config_get_float: Option<unsafe extern "C" fn(*const c_char, f32) -> f32>,
    pub config_get_bool: Option<unsafe extern "C" fn(*const c_char, i32) -> i32>,
    pub config_get_string:
        Option<unsafe extern "C" fn(*const c_char, *mut c_char, u32, *const c_char) -> i32>,
    pub config_set_int: Option<unsafe extern "C" fn(*const c_char, i32) -> i32>,
    pub config_set_float: Option<unsafe extern "C" fn(*const c_char, f32) -> i32>,
    pub config_set_bool: Option<unsafe extern "C" fn(*const c_char, i32) -> i32>,
    pub config_set_string: Option<unsafe extern "C" fn(*const c_char, *const c_char) -> i32>,

    pub log_info: Option<unsafe extern "C" fn(*const c_char)>,
    pub log_warn: Option<unsafe extern "C" fn(*const c_char)>,
    pub log_error: Option<unsafe extern "C" fn(*const c_char)>,

    pub log_path: *const c_char,

    pub toml_section_exists: Option<unsafe extern "C" fn(*const c_char) -> i32>,
    pub toml_get_bool: Option<unsafe extern "C" fn(*const c_char, *const c_char, i32) -> i32>,
    pub toml_get_int: Option<unsafe extern "C" fn(*const c_char, *const c_char, i32) -> i32>,
    pub toml_get_float: Option<unsafe extern "C" fn(*const c_char, *const c_char, f32) -> f32>,
    pub toml_get_string: Option<
        unsafe extern "C" fn(*const c_char, *const c_char, *mut c_char, u32, *const c_char) -> i32,
    >,

    pub get_manifest_path: Option<unsafe extern "C" fn() -> *const c_char>,

    pub reload_mod: Option<unsafe extern "C" fn(*const c_char) -> i32>,

    pub register_present_callback:
        Option<unsafe extern "C" fn(Option<ChuModPresentCallback>) -> i32>,
    pub register_reset_callback: Option<unsafe extern "C" fn(Option<ChuModResetCallback>) -> i32>,
    pub set_frame_lock: Option<unsafe extern "C" fn(u32) -> i32>,
    pub get_d3d9_device: Option<unsafe extern "C" fn() -> *mut c_void>,
    pub get_game_hwnd: Option<unsafe extern "C" fn() -> usize>,
}

fn to_c_bytes(s: &str) -> Vec<u8> {
    let mut v = Vec::with_capacity(s.len() + 1);
    for &b in s.as_bytes() {
        v.push(if b == 0 { b' ' } else { b });
    }
    v.push(0);
    v
}

pub struct ApiHelper {
    api: *const ChuModAPI,
}

impl ApiHelper {
    pub fn new(api: *const ChuModAPI) -> Option<Self> {
        if api.is_null() {
            return None;
        }
        let sz = unsafe { (*api).struct_size } as usize;
        if sz < core::mem::size_of::<u32>() {
            return None;
        }
        Some(Self { api })
    }

    #[inline]
    fn has_field(&self, field_end: usize) -> bool {
        if self.api.is_null() {
            return false;
        }
        let sz = unsafe { (*self.api).struct_size } as usize;
        sz >= field_end
    }

    pub fn log_info(&self, msg: &str) {
        let end = offset_of!(ChuModAPI, log_info) + core::mem::size_of::<usize>();
        if self.has_field(end) {
            if let Some(f) = unsafe { (*self.api).log_info } {
                let c = to_c_bytes(msg);
                unsafe { f(c.as_ptr().cast()) };
            }
        }
    }

    pub fn log_warn(&self, msg: &str) {
        let end = offset_of!(ChuModAPI, log_warn) + core::mem::size_of::<usize>();
        if self.has_field(end) {
            if let Some(f) = unsafe { (*self.api).log_warn } {
                let c = to_c_bytes(msg);
                unsafe { f(c.as_ptr().cast()) };
            }
        }
    }

    #[allow(dead_code)]
    pub fn log_error(&self, msg: &str) {
        let end = offset_of!(ChuModAPI, log_error) + core::mem::size_of::<usize>();
        if self.has_field(end) {
            if let Some(f) = unsafe { (*self.api).log_error } {
                let c = to_c_bytes(msg);
                unsafe { f(c.as_ptr().cast()) };
            }
        }
    }

    pub fn toml_section_exists(&self, section: &str) -> bool {
        let end = offset_of!(ChuModAPI, toml_section_exists) + core::mem::size_of::<usize>();
        if !self.has_field(end) {
            return false;
        }
        let Some(f) = (unsafe { (*self.api).toml_section_exists }) else {
            return false;
        };
        let s = to_c_bytes(section);
        unsafe { f(s.as_ptr().cast()) != 0 }
    }

    pub fn toml_get_int(&self, section: &str, key: &str, default: i32) -> i32 {
        let end = offset_of!(ChuModAPI, toml_get_int) + core::mem::size_of::<usize>();
        if !self.has_field(end) {
            return default;
        }
        let Some(f) = (unsafe { (*self.api).toml_get_int }) else {
            return default;
        };
        let s = to_c_bytes(section);
        let k = to_c_bytes(key);
        unsafe { f(s.as_ptr().cast(), k.as_ptr().cast(), default) }
    }

    pub fn toml_get_string(&self, section: &str, key: &str, default: &str) -> String {
        let end = offset_of!(ChuModAPI, toml_get_string) + core::mem::size_of::<usize>();
        if !self.has_field(end) {
            return default.to_owned();
        }
        let Some(f) = (unsafe { (*self.api).toml_get_string }) else {
            return default.to_owned();
        };
        let s = to_c_bytes(section);
        let k = to_c_bytes(key);
        let d = to_c_bytes(default);
        let mut buf = [0u8; 256];
        let rc = unsafe {
            f(
                s.as_ptr().cast(),
                k.as_ptr().cast(),
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                d.as_ptr().cast(),
            )
        };
        if rc < 0 {
            return default.to_owned();
        }
        buf[buf.len() - 1] = 0;
        unsafe { CStr::from_ptr(buf.as_ptr().cast()) }
            .to_string_lossy()
            .into_owned()
    }

    pub fn config_get_int(&self, key: &str, default: i32) -> i32 {
        let end = offset_of!(ChuModAPI, config_get_int) + core::mem::size_of::<usize>();
        if !self.has_field(end) {
            return default;
        }
        let Some(f) = (unsafe { (*self.api).config_get_int }) else {
            return default;
        };
        let k = to_c_bytes(key);
        unsafe { f(k.as_ptr().cast(), default) }
    }

    pub fn config_get_string(&self, key: &str, default: &str) -> String {
        let end = offset_of!(ChuModAPI, config_get_string) + core::mem::size_of::<usize>();
        if !self.has_field(end) {
            return default.to_owned();
        }
        let Some(f) = (unsafe { (*self.api).config_get_string }) else {
            return default.to_owned();
        };
        let k = to_c_bytes(key);
        let d = to_c_bytes(default);
        let mut buf = [0u8; 256];
        let rc = unsafe {
            f(
                k.as_ptr().cast(),
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                d.as_ptr().cast(),
            )
        };
        if rc < 0 {
            return default.to_owned();
        }
        buf[buf.len() - 1] = 0;
        unsafe { CStr::from_ptr(buf.as_ptr().cast()) }
            .to_string_lossy()
            .into_owned()
    }
}

#[derive(Default)]
pub struct ChuModConfigOverrides {
    pub port: Option<u16>,
    pub boot_delay_ms: Option<u32>,
    pub override_ip: Option<String>,
    pub initial_ui_style_arcade: Option<bool>,
}

pub fn read_chumod_overrides(api: &ApiHelper) -> ChuModConfigOverrides {
    let mut ov = ChuModConfigOverrides::default();

    for sec in ["ChuniPicker", "config"] {
        if !api.toml_section_exists(sec) {
            continue;
        }
        let p = api.toml_get_int(sec, "port", -1);
        if (1..=65535).contains(&p) {
            ov.port = Some(p as u16);
        }
        let delay = api.toml_get_int(sec, "boot_delay_ms", -1);
        if delay >= 0 {
            ov.boot_delay_ms = Some(delay as u32);
        }
        let ip = api.toml_get_string(sec, "ip", "");
        if !ip.trim().is_empty() {
            ov.override_ip = Some(ip.trim().to_owned());
        }
        let style = api.toml_get_string(sec, "ui_style", "");
        if style.trim().eq_ignore_ascii_case("arcade") {
            ov.initial_ui_style_arcade = Some(true);
        } else if style.trim().eq_ignore_ascii_case("flat") {
            ov.initial_ui_style_arcade = Some(false);
        }
    }

    if ov.port.is_none() {
        let p = api.config_get_int("port", -1);
        if (1..=65535).contains(&p) {
            ov.port = Some(p as u16);
        }
    }
    if ov.boot_delay_ms.is_none() {
        let delay = api.config_get_int("boot_delay_ms", -1);
        if delay >= 0 {
            ov.boot_delay_ms = Some(delay as u32);
        }
    }
    if ov.override_ip.is_none() {
        let ip = api.config_get_string("ip", "");
        if !ip.trim().is_empty() {
            ov.override_ip = Some(ip.trim().to_owned());
        }
    }
    if ov.initial_ui_style_arcade.is_none() {
        let style = api.config_get_string("ui_style", "");
        if style.trim().eq_ignore_ascii_case("arcade") {
            ov.initial_ui_style_arcade = Some(true);
        } else if style.trim().eq_ignore_ascii_case("flat") {
            ov.initial_ui_style_arcade = Some(false);
        }
    }

    ov
}

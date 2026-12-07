use crate::music_db::MusicDb;
use crate::win32::{self, CreateEventW, GetTickCount, ResetEvent, SetEvent, HANDLE, SYSTEMTIME};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

pub const ACK_IDLE: i32 = 0;
pub const ACK_OK_JUMPED: i32 = 1;
pub const ACK_NOT_IN_SELECT: i32 = 2;
pub const ACK_SONG_NOT_FOUND: i32 = 3;
pub const ACK_BUSY_ANIMATING: i32 = 4;

pub const IN_SELECT_HEARTBEAT_TIMEOUT_MS: u32 = 600;
const MAX_HISTORY_ITEMS: usize = 20;

#[derive(Clone)]
pub struct HistoryItem {
    pub ts: String,
    pub music_id: i32,
    pub title: String,
    pub ok: bool,
    pub code: String,
    pub message: String,
}

pub struct Config {
    pub game_dir: PathBuf,
    pub dll_dir: PathBuf,
    pub port: u16,
    pub boot_delay_ms: u32,
    pub override_ip: String,
    pub ini_path: PathBuf,
    pub ini_section: String,
    pub initial_ui_style_arcade: bool,
    pub loader_name: &'static str,
}

pub struct SharedData {
    pub db: MusicDb,
    pub lan_ips: Vec<String>,
    pub history: VecDeque<HistoryItem>,
    pub asset_cache: HashMap<String, Arc<Vec<u8>>>,
    pub bg_scene_json: Option<Arc<Vec<u8>>>,
    pub bg_dds_allowlist: HashMap<String, PathBuf>,
}

pub struct JukeboxRuntime {
    pub cfg: Config,

    pub req_seq: AtomicI32,
    pub ack_seq: AtomicI32,
    pub req_music_id: AtomicI32,
    pub ack_status: AtomicI32,
    pub ack_cat_tab: AtomicI32,
    pub ack_music_idx: AtomicI32,
    pub ack_music_id: AtomicI32,

    pub in_select: AtomicI32,
    pub heartbeat_ms: AtomicU32,
    pub play_select_state: AtomicI32,
    pub impl_state: AtomicI32,
    pub cur_music_id: AtomicI32,
    pub cur_diff: AtomicI32,
    pub cur_cat_tab: AtomicI32,
    pub cur_music_idx: AtomicI32,

    pub stop_flag: AtomicBool,
    pub ui_style_arcade: AtomicBool,
    pub ack_event: AtomicUsize,
    pub jump_lock: Mutex<()>,
    pub reload_lock: Mutex<()>,
    pub last_reload_ms: AtomicU32,
    pub shared: Mutex<SharedData>,
}

static RUNTIME: OnceLock<JukeboxRuntime> = OnceLock::new();

pub fn init_runtime(cfg: Config) -> &'static JukeboxRuntime {
    RUNTIME.get_or_init(|| {
        let ack_ev = unsafe { CreateEventW(null_mut(), 0, 0, core::ptr::null()) };
        let initial_arcade = cfg.initial_ui_style_arcade;
        JukeboxRuntime {
            cfg,
            req_seq: AtomicI32::new(0),
            ack_seq: AtomicI32::new(0),
            req_music_id: AtomicI32::new(0),
            ack_status: AtomicI32::new(ACK_IDLE),
            ack_cat_tab: AtomicI32::new(-1),
            ack_music_idx: AtomicI32::new(-1),
            ack_music_id: AtomicI32::new(-1),
            in_select: AtomicI32::new(0),
            heartbeat_ms: AtomicU32::new(0),
            play_select_state: AtomicI32::new(-1),
            impl_state: AtomicI32::new(-1),
            cur_music_id: AtomicI32::new(-1),
            cur_diff: AtomicI32::new(-1),
            cur_cat_tab: AtomicI32::new(-1),
            cur_music_idx: AtomicI32::new(-1),
            stop_flag: AtomicBool::new(false),
            ui_style_arcade: AtomicBool::new(initial_arcade),
            ack_event: AtomicUsize::new(ack_ev as usize),
            jump_lock: Mutex::new(()),
            reload_lock: Mutex::new(()),
            last_reload_ms: AtomicU32::new(0),
            shared: Mutex::new(SharedData {
                db: MusicDb::default(),
                lan_ips: Vec::new(),
                history: VecDeque::with_capacity(MAX_HISTORY_ITEMS),
                asset_cache: HashMap::new(),
                bg_scene_json: None,
                bg_dds_allowlist: HashMap::new(),
            }),
        }
    })
}

pub fn runtime() -> Option<&'static JukeboxRuntime> {
    RUNTIME.get()
}

impl JukeboxRuntime {
    /// Returns true only if `PlaySelect::Update` ran recently AND reported ready browsing state.
    /// Prevents `in_select` from getting stuck `true` after leaving the Music Select screen.
    pub fn is_in_select(&self) -> bool {
        if self.in_select.load(Ordering::Acquire) == 0 {
            return false;
        }
        let hb = self.heartbeat_ms.load(Ordering::Acquire);
        if hb == 0 {
            return false;
        }
        let now = unsafe { GetTickCount() };
        now.wrapping_sub(hb) <= IN_SELECT_HEARTBEAT_TIMEOUT_MS
    }

    pub fn reset_ack(&self) {
        let ev = self.ack_event.load(Ordering::Acquire);
        if ev != 0 {
            unsafe {
                ResetEvent(ev as HANDLE);
            }
        }
    }

    pub fn signal_ack(&self) {
        let ev = self.ack_event.load(Ordering::Acquire);
        if ev != 0 {
            unsafe {
                SetEvent(ev as HANDLE);
            }
        }
    }

    pub fn close_ack_event(&self) {
        let ev = self.ack_event.swap(0, Ordering::AcqRel);
        if ev != 0 {
            unsafe {
                win32::CloseHandle(ev as HANDLE);
            }
        }
    }

    pub fn push_history(&self, music_id: i32, title: &str, ok: bool, code: &str, message: &str) {
        let mut st = SYSTEMTIME {
            wYear: 0,
            wMonth: 0,
            wDayOfWeek: 0,
            wDay: 0,
            wHour: 0,
            wMinute: 0,
            wSecond: 0,
            wMilliseconds: 0,
        };
        unsafe { win32::GetLocalTime(&mut st) };
        let ts = format!("{:02}:{:02}:{:02}", st.wHour, st.wMinute, st.wSecond);
        if let Ok(mut guard) = self.shared.lock() {
            if guard.history.len() >= MAX_HISTORY_ITEMS {
                guard.history.pop_back();
            }
            guard.history.push_front(HistoryItem {
                ts,
                music_id,
                title: title.to_owned(),
                ok,
                code: code.to_owned(),
                message: message.to_owned(),
            });
        }
    }
}

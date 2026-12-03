use crate::state::{
    runtime, ACK_BUSY_ANIMATING, ACK_NOT_IN_SELECT, ACK_OK_JUMPED, ACK_SONG_NOT_FOUND,
};
use crate::win32::{
    FlushInstructionCache, GetCurrentProcess, GetTickCount, Sleep, VirtualProtect,
    IMAGE_DOS_HEADER, IMAGE_DOS_SIGNATURE, IMAGE_NT_HEADERS32, IMAGE_NT_SIGNATURE, PAGE_READWRITE,
};
use core::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicUsize, Ordering};

const CHUSAN_STATIC_BASE: usize = 0x0040_0000;
const fn rva(va: usize) -> usize {
    va - CHUSAN_STATIC_BASE
}

// Verified CHUNITHM MATE (2.50) static RVAs (never hook 0x01929e48 owned by chuni_abort.dll)
const RVA_PLAY_SELECT_VTABLE: usize = rva(0x0192_b0ec);
const RVA_PLAY_SELECT_UPDATE: usize = rva(0x0040_8206);
const RVA_FN_ANIM_GET: usize = rva(0x0102_2dd0);
const RVA_FN_ANIM_SET: usize = rva(0x0102_2f70);
const RVA_FN_GET_CATEGORY: usize = rva(0x00bd_a1b0);
const RVA_FN_IS_VALID_ENTRY: usize = rva(0x00b7_2020);
const RVA_FN_IS_SCROLL_IDLE: usize = rva(0x00cc_29d0);
const RVA_FN_UPDATE_GUIDE: usize = rva(0x00cc_42c0);
const RVA_FN_JUMP_TO: usize = rva(0x00cc_24b0);

// Struct offsets inside projGame::PlaySelect and projView::PlaySelectMusicObject::Impl
const OFF_PS_CUR_STATE: usize = 0x10;
const OFF_PS_NEXT_STATE: usize = 0x14;
const OFF_PS_IS_PAUSED: usize = 0x65;
const OFF_PS_MUSIC_OBJ: usize = 0x6c;

const OFF_MO_IMPL: usize = 0x08;

const OFF_IMPL_CUR_STATE: usize = 0x10;
const OFF_IMPL_NEXT_STATE: usize = 0x14;
const OFF_IMPL_ENTER_ANIM: usize = 0x7c;
const OFF_IMPL_CUR_CAT_TAB: usize = 0xec;
const OFF_IMPL_CUR_MUSIC_IDX: usize = 0xf0;
const OFF_IMPL_CENTER_ENTRY: usize = 0x564;
const OFF_IMPL_CAT_LIST: usize = 0xb3c;
const OFF_IMPL_VIS_BEGIN: usize = 0xb48;
const OFF_IMPL_VIS_END: usize = 0xb4c;
const OFF_IMPL_SCROLL_ANIM: usize = 0xb54;
const OFF_IMPL_CUR_DIFF: usize = 0xbd6;
const OFF_IMPL_IS_LOCKED: usize = 0xbfc;
const OFF_IMPL_DETAIL_SYNCED: usize = 0xbfe;
const OFF_IMPL_DELAY_COUNTDOWN: usize = 0x1000;

const OFF_CAT_BEGIN: usize = 0x20;
const OFF_CAT_END: usize = 0x24;
const MUSIC_ENTRY_STRIDE: usize = 0x11c;
const OFF_ENTRY_MUSIC_ID: usize = 0x00;
const OFF_ENTRY_IS_HIDDEN: usize = 0x7c;

const BUSY_WAIT_TIMEOUT_MS: u32 = 600;
const MIN_VALID_ADDR: usize = 0x0001_0000;
const MAX_TAB_ENTRIES: usize = 16384;

type FnPlaySelectUpdate = unsafe extern "thiscall" fn(*mut c_void);
type FnAnimGet = unsafe extern "thiscall" fn(*mut c_void) -> u32;
type FnAnimSet = unsafe extern "thiscall" fn(*mut c_void, u32);
type FnGetCategory = unsafe extern "thiscall" fn(*mut c_void, u32) -> *mut c_void;
type FnIsValidEntry = unsafe extern "thiscall" fn(*mut c_void) -> u8;
type FnIsScrollIdle = unsafe extern "thiscall" fn(*mut c_void) -> u8;
type FnUpdateGuide = unsafe extern "thiscall" fn(*mut c_void);
type FnJumpTo = unsafe extern "thiscall" fn(*mut c_void, u32, u32, u32);

// Verified CHUNITHM MATE (2.50) code fingerprints used when chaining onto an existing vtable hook
const SIG_PLAY_SELECT_UPDATE: [u8; 5] = [0xE9, 0x65, 0x6A, 0xA0, 0x00];
const SIG_FN_JUMP_TO: [u8; 11] = [
    0x56, 0xFF, 0x74, 0x24, 0x10, 0x8B, 0xF1, 0xFF, 0x74, 0x24, 0x10,
];

static EXE_BASE: AtomicUsize = AtomicUsize::new(0);
static ORIG_PLAY_SELECT_UPDATE: AtomicUsize = AtomicUsize::new(0);
static HOOK_INSTALLED: AtomicBool = AtomicBool::new(false);
static PENDING_SEQ: AtomicI32 = AtomicI32::new(0);
static PENDING_TICK: AtomicU32 = AtomicU32::new(0);
static ACTIVE_HOOK_CALLS: AtomicU32 = AtomicU32::new(0);

struct HookCallGuard;

impl HookCallGuard {
    #[inline(always)]
    fn enter() -> Self {
        ACTIVE_HOOK_CALLS.fetch_add(1, Ordering::AcqRel);
        Self
    }
}

impl Drop for HookCallGuard {
    #[inline(always)]
    fn drop(&mut self) {
        ACTIVE_HOOK_CALLS.fetch_sub(1, Ordering::Release);
    }
}

pub fn is_hook_installed() -> bool {
    HOOK_INSTALLED.load(Ordering::Acquire)
}

#[inline(always)]
fn rva_addr(off: usize) -> usize {
    EXE_BASE.load(Ordering::Relaxed) + off
}

#[inline(always)]
unsafe fn rd_i32(ptr: usize) -> i32 {
    *(ptr as *const i32)
}

#[inline(always)]
unsafe fn rd_u32(ptr: usize) -> u32 {
    *(ptr as *const u32)
}

#[inline(always)]
unsafe fn rd_u8(ptr: usize) -> u8 {
    *(ptr as *const u8)
}

#[inline(always)]
unsafe fn rd_usize(ptr: usize) -> usize {
    *(ptr as *const usize)
}

unsafe fn get_tab_entry_count(impl_ptr: *mut c_void, cat_id: u32) -> u32 {
    let fn_get_cat: FnGetCategory = core::mem::transmute(rva_addr(RVA_FN_GET_CATEGORY));
    let cat_list = (impl_ptr as usize + OFF_IMPL_CAT_LIST) as *mut c_void;
    let cat = fn_get_cat(cat_list, cat_id);
    if (cat as usize) < MIN_VALID_ADDR {
        return 0;
    }
    let begin = rd_usize(cat as usize + OFF_CAT_BEGIN);
    let end = rd_usize(cat as usize + OFF_CAT_END);
    if begin < MIN_VALID_ADDR || end <= begin {
        return 0;
    }
    let count = (end - begin) / MUSIC_ENTRY_STRIDE;
    if count > MAX_TAB_ENTRIES {
        return 0;
    }
    count as u32
}

unsafe fn find_music_in_tab(impl_ptr: *mut c_void, cat_id: u32, target_id: i32) -> Option<u32> {
    let fn_get_cat: FnGetCategory = core::mem::transmute(rva_addr(RVA_FN_GET_CATEGORY));
    let fn_is_valid: FnIsValidEntry = core::mem::transmute(rva_addr(RVA_FN_IS_VALID_ENTRY));

    let cat_list = (impl_ptr as usize + OFF_IMPL_CAT_LIST) as *mut c_void;
    let cat = fn_get_cat(cat_list, cat_id);
    if (cat as usize) < MIN_VALID_ADDR {
        return None;
    }
    let begin = rd_usize(cat as usize + OFF_CAT_BEGIN);
    let end = rd_usize(cat as usize + OFF_CAT_END);
    if begin < MIN_VALID_ADDR || end <= begin {
        return None;
    }

    let count = (end - begin) / MUSIC_ENTRY_STRIDE;
    if count > MAX_TAB_ENTRIES {
        return None;
    }
    for i in 0..count as u32 {
        let entry = begin + (i as usize) * MUSIC_ENTRY_STRIDE;
        if rd_i32(entry + OFF_ENTRY_MUSIC_ID) != target_id {
            continue;
        }
        if rd_u8(entry + OFF_ENTRY_IS_HIDDEN) != 0 {
            continue;
        }
        if fn_is_valid(entry as *mut c_void) != 1 {
            continue;
        }
        return Some(i);
    }
    None
}

unsafe fn find_music_across_tabs(
    impl_ptr: *mut c_void,
    target_id: i32,
    cur_tab: u32,
) -> Option<(u32, u32)> {
    let vis_begin = rd_usize(impl_ptr as usize + OFF_IMPL_VIS_BEGIN) as *const u32;
    let vis_end = rd_usize(impl_ptr as usize + OFF_IMPL_VIS_END) as *const u32;
    if (vis_begin as usize) < MIN_VALID_ADDR || (vis_end as usize) < MIN_VALID_ADDR || vis_end <= vis_begin {
        return None;
    }

    let num_tabs = ((vis_end as usize - vis_begin as usize) / core::mem::size_of::<u32>()) as u32;
    if num_tabs == 0 || num_tabs > 128 {
        return None;
    }

    if cur_tab < num_tabs {
        if let Some(idx) = find_music_in_tab(impl_ptr, *vis_begin.add(cur_tab as usize), target_id) {
            return Some((cur_tab, idx));
        }
    }

    let mut largest_tab = 0u32;
    let mut largest_count = 0u32;
    for t in 0..num_tabs {
        let cnt = get_tab_entry_count(impl_ptr, *vis_begin.add(t as usize));
        if cnt > largest_count {
            largest_count = cnt;
            largest_tab = t;
        }
    }
    if largest_tab != cur_tab && largest_count > 0 {
        if let Some(idx) =
            find_music_in_tab(impl_ptr, *vis_begin.add(largest_tab as usize), target_id)
        {
            return Some((largest_tab, idx));
        }
    }

    for t in 0..num_tabs {
        if t == cur_tab || t == largest_tab {
            continue;
        }
        if let Some(idx) = find_music_in_tab(impl_ptr, *vis_begin.add(t as usize), target_id) {
            return Some((t, idx));
        }
    }
    None
}

fn ack_request(seq: i32, status: i32, tab: i32, idx: i32, mid: i32) {
    if let Some(rt) = runtime() {
        rt.ack_status.store(status, Ordering::Relaxed);
        rt.ack_cat_tab.store(tab, Ordering::Relaxed);
        rt.ack_music_idx.store(idx, Ordering::Relaxed);
        rt.ack_music_id.store(mid, Ordering::Relaxed);
        rt.ack_seq.store(seq, Ordering::Release);
        rt.signal_ack();
    }
    PENDING_SEQ.store(0, Ordering::Relaxed);
    PENDING_TICK.store(0, Ordering::Relaxed);
}

unsafe extern "thiscall" fn hook_play_select_update(play_select: *mut c_void) {
    let _call_guard = HookCallGuard::enter();
    if (play_select as usize) >= MIN_VALID_ADDR {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if let Some(rt) = runtime() {
                let fn_anim_get: FnAnimGet = core::mem::transmute(rva_addr(RVA_FN_ANIM_GET));
                let fn_anim_set: FnAnimSet = core::mem::transmute(rva_addr(RVA_FN_ANIM_SET));
                let fn_is_scroll_idle: FnIsScrollIdle =
                    core::mem::transmute(rva_addr(RVA_FN_IS_SCROLL_IDLE));
                let fn_update_guide: FnUpdateGuide =
                    core::mem::transmute(rva_addr(RVA_FN_UPDATE_GUIDE));
                let fn_jump_to: FnJumpTo = core::mem::transmute(rva_addr(RVA_FN_JUMP_TO));

                let ps = play_select as usize;
                let ps_state = rd_i32(ps + OFF_PS_CUR_STATE);
                let ps_next = rd_i32(ps + OFF_PS_NEXT_STATE);
                let ps_paused = rd_u8(ps + OFF_PS_IS_PAUSED);
                let music_obj = rd_usize(ps + OFF_PS_MUSIC_OBJ);
                let impl_addr = if music_obj >= MIN_VALID_ADDR {
                    rd_usize(music_obj + OFF_MO_IMPL)
                } else {
                    0
                };

                let impl_state = if impl_addr >= MIN_VALID_ADDR {
                    rd_i32(impl_addr + OFF_IMPL_CUR_STATE)
                } else {
                    -1
                };
                let impl_next = if impl_addr >= MIN_VALID_ADDR {
                    rd_i32(impl_addr + OFF_IMPL_NEXT_STATE)
                } else {
                    -1
                };

                let in_music_browse = ps_paused == 0
                    && ps_state == 4
                    && ps_next < 0
                    && impl_addr >= MIN_VALID_ADDR
                    && impl_state == 4
                    && impl_next < 0;

                let mut ready_to_jump = false;
                if in_music_browse {
                    let delay = rd_u32(impl_addr + OFF_IMPL_DELAY_COUNTDOWN);
                    let is_locked = rd_u8(impl_addr + OFF_IMPL_IS_LOCKED);
                    let anim1 = fn_anim_get((impl_addr + OFF_IMPL_ENTER_ANIM) as *mut c_void);
                    let anim2 = fn_anim_get((impl_addr + OFF_IMPL_SCROLL_ANIM) as *mut c_void);
                    let scroll_idle = fn_is_scroll_idle(impl_addr as *mut c_void);
                    if delay == 0
                        && is_locked == 0
                        && anim1 == 5
                        && (anim2 == 0 || anim2 == 7)
                        && scroll_idle == 1
                    {
                        ready_to_jump = true;
                    }
                }

                rt.play_select_state.store(ps_state, Ordering::Relaxed);
                rt.impl_state.store(impl_state, Ordering::Relaxed);
                rt.heartbeat_ms.store(GetTickCount(), Ordering::Release);
                rt.in_select
                    .store(if ready_to_jump { 1 } else { 0 }, Ordering::Release);

                if impl_addr >= MIN_VALID_ADDR {
                    rt.cur_music_id.store(
                        rd_i32(impl_addr + OFF_IMPL_CENTER_ENTRY + OFF_ENTRY_MUSIC_ID),
                        Ordering::Relaxed,
                    );
                    rt.cur_diff
                        .store(rd_u8(impl_addr + OFF_IMPL_CUR_DIFF) as i32, Ordering::Relaxed);
                    rt.cur_cat_tab
                        .store(rd_i32(impl_addr + OFF_IMPL_CUR_CAT_TAB), Ordering::Relaxed);
                    rt.cur_music_idx.store(
                        rd_i32(impl_addr + OFF_IMPL_CUR_MUSIC_IDX),
                        Ordering::Relaxed,
                    );
                } else {
                    rt.cur_music_id.store(-1, Ordering::Relaxed);
                    rt.cur_diff.store(-1, Ordering::Relaxed);
                    rt.cur_cat_tab.store(-1, Ordering::Relaxed);
                    rt.cur_music_idx.store(-1, Ordering::Relaxed);
                }

                let req_seq = rt.req_seq.load(Ordering::Acquire);
                let ack_seq = rt.ack_seq.load(Ordering::Relaxed);
                if req_seq != ack_seq {
                    if PENDING_SEQ.load(Ordering::Relaxed) != req_seq {
                        PENDING_SEQ.store(req_seq, Ordering::Relaxed);
                        PENDING_TICK.store(GetTickCount(), Ordering::Relaxed);
                    }

                    if !in_music_browse {
                        ack_request(req_seq, ACK_NOT_IN_SELECT, -1, -1, -1);
                    } else if !ready_to_jump {
                        let elapsed =
                            GetTickCount().wrapping_sub(PENDING_TICK.load(Ordering::Relaxed));
                        if elapsed >= BUSY_WAIT_TIMEOUT_MS {
                            ack_request(req_seq, ACK_BUSY_ANIMATING, -1, -1, -1);
                        }
                    } else {
                        let target_id = rt.req_music_id.load(Ordering::Relaxed);
                        let cur_tab = rd_u32(impl_addr + OFF_IMPL_CUR_CAT_TAB);
                        if let Some((found_tab, found_idx)) =
                            find_music_across_tabs(impl_addr as *mut c_void, target_id, cur_tab)
                        {
                            fn_update_guide(impl_addr as *mut c_void);
                            fn_jump_to(impl_addr as *mut c_void, found_tab, found_tab, found_idx);
                            *((impl_addr + OFF_IMPL_DETAIL_SYNCED) as *mut u8) = 0;
                            let scroll_anim = (impl_addr + OFF_IMPL_SCROLL_ANIM) as *mut c_void;
                            if fn_anim_get(scroll_anim) == 0 {
                                fn_anim_set(scroll_anim, 7);
                            }

                            let jumped_id =
                                rd_i32(impl_addr + OFF_IMPL_CENTER_ENTRY + OFF_ENTRY_MUSIC_ID);
                            rt.cur_music_id.store(jumped_id, Ordering::Relaxed);
                            rt.cur_cat_tab.store(found_tab as i32, Ordering::Relaxed);
                            rt.cur_music_idx.store(found_idx as i32, Ordering::Relaxed);
                            ack_request(
                                req_seq,
                                ACK_OK_JUMPED,
                                found_tab as i32,
                                found_idx as i32,
                                jumped_id,
                            );
                        } else {
                            ack_request(req_seq, ACK_SONG_NOT_FOUND, -1, -1, target_id);
                        }
                    }
                }
            }
        }));
    }

    let orig = ORIG_PLAY_SELECT_UPDATE.load(Ordering::Acquire);
    if orig != 0 {
        let fn_orig: FnPlaySelectUpdate = core::mem::transmute(orig);
        fn_orig(play_select);
    }
}

pub unsafe fn install_hook(exe_base: usize) -> bool {
    if HOOK_INSTALLED.load(Ordering::Acquire) {
        return true;
    }
    if exe_base == 0 {
        return false;
    }
    EXE_BASE.store(exe_base, Ordering::Release);

    let dos = &*(exe_base as *const IMAGE_DOS_HEADER);
    if dos.e_magic != IMAGE_DOS_SIGNATURE {
        return false;
    }
    if dos.e_lfanew <= 0 || (dos.e_lfanew as usize) >= 0x10000 {
        return false;
    }
    let nt = &*((exe_base + dos.e_lfanew as usize) as *const IMAGE_NT_HEADERS32);
    if nt.Signature != IMAGE_NT_SIGNATURE {
        return false;
    }
    let img_sz = nt.OptionalHeader.SizeOfImage as usize;
    let required_rvas = [
        RVA_PLAY_SELECT_VTABLE + core::mem::size_of::<usize>(),
        RVA_PLAY_SELECT_UPDATE + 1,
        RVA_FN_ANIM_GET + 1,
        RVA_FN_ANIM_SET + 1,
        RVA_FN_GET_CATEGORY + 1,
        RVA_FN_IS_VALID_ENTRY + 1,
        RVA_FN_IS_SCROLL_IDLE + 1,
        RVA_FN_UPDATE_GUIDE + 1,
        RVA_FN_JUMP_TO + 1,
    ];
    if required_rvas.iter().any(|&r| r > img_sz) {
        return false;
    }

    let slot = (exe_base + RVA_PLAY_SELECT_VTABLE) as *mut usize;
    let expected = exe_base + RVA_PLAY_SELECT_UPDATE;
    let hook_addr = hook_play_select_update as *const () as usize;
    let current_fn = *slot;
    if current_fn != expected {
        if current_fn < MIN_VALID_ADDR || current_fn == hook_addr {
            return false;
        }
        let upd_slice = core::slice::from_raw_parts(
            (exe_base + RVA_PLAY_SELECT_UPDATE) as *const u8,
            SIG_PLAY_SELECT_UPDATE.len(),
        );
        let jump_slice = core::slice::from_raw_parts(
            (exe_base + RVA_FN_JUMP_TO) as *const u8,
            SIG_FN_JUMP_TO.len(),
        );
        if upd_slice != SIG_PLAY_SELECT_UPDATE || jump_slice != SIG_FN_JUMP_TO {
            return false;
        }
    }

    ORIG_PLAY_SELECT_UPDATE.store(current_fn, Ordering::Release);

    let mut old_prot = 0u32;
    if VirtualProtect(
        slot as *mut c_void,
        core::mem::size_of::<usize>(),
        PAGE_READWRITE,
        &mut old_prot,
    ) == 0
    {
        return false;
    }

    let patched = AtomicUsize::from_ptr(slot)
        .compare_exchange(
            current_fn,
            hook_addr,
            Ordering::AcqRel,
            Ordering::Acquire,
        )
        .is_ok();

    let mut dummy = 0u32;
    VirtualProtect(
        slot as *mut c_void,
        core::mem::size_of::<usize>(),
        old_prot,
        &mut dummy,
    );
    FlushInstructionCache(
        GetCurrentProcess(),
        slot as *const c_void,
        core::mem::size_of::<usize>(),
    );
    if patched {
        HOOK_INSTALLED.store(true, Ordering::Release);
    }
    patched
}

pub unsafe fn uninstall_hook() {
    if !HOOK_INSTALLED.swap(false, Ordering::AcqRel) {
        return;
    }
    let orig = ORIG_PLAY_SELECT_UPDATE.load(Ordering::Acquire);
    let exe_base = EXE_BASE.load(Ordering::Acquire);
    if orig == 0 || exe_base == 0 {
        return;
    }

    let slot = (exe_base + RVA_PLAY_SELECT_VTABLE) as *mut usize;
    let mut old_prot = 0u32;
    if VirtualProtect(
        slot as *mut c_void,
        core::mem::size_of::<usize>(),
        PAGE_READWRITE,
        &mut old_prot,
    ) != 0
    {
        let _ = AtomicUsize::from_ptr(slot).compare_exchange(
            hook_play_select_update as *const () as usize,
            orig,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
        let mut dummy = 0u32;
        VirtualProtect(
            slot as *mut c_void,
            core::mem::size_of::<usize>(),
            old_prot,
            &mut dummy,
        );
        FlushInstructionCache(
            GetCurrentProcess(),
            slot as *const c_void,
            core::mem::size_of::<usize>(),
        );
    }

    PENDING_SEQ.store(0, Ordering::Release);
    PENDING_TICK.store(0, Ordering::Release);
    for _ in 0..500 {
        if ACTIVE_HOOK_CALLS.load(Ordering::Acquire) == 0 {
            break;
        }
        Sleep(1);
    }
}

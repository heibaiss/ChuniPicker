use crate::state::{
    runtime, ACK_BUSY_ANIMATING, ACK_NOT_IN_SELECT, ACK_OK_JUMPED, ACK_SONG_NOT_FOUND,
};
use crate::win32::{
    FlushInstructionCache, GetCurrentProcess, GetTickCount, Sleep, VirtualProtect, VirtualQuery,
    IMAGE_DOS_HEADER, IMAGE_DOS_SIGNATURE, IMAGE_FILE_HEADER, IMAGE_FILE_MACHINE_I386,
    IMAGE_NT_HEADERS32, IMAGE_NT_OPTIONAL_HDR32_MAGIC, IMAGE_NT_SIGNATURE,
    IMAGE_OPTIONAL_HEADER32, IMAGE_SECTION_HEADER, MEMORY_BASIC_INFORMATION, MEM_COMMIT,
    PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_WRITECOPY, PAGE_GUARD, PAGE_READONLY,
    PAGE_READWRITE, PAGE_WRITECOPY,
};
use core::ffi::c_void;
use core::mem::size_of;
use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicUsize, Ordering};
use std::sync::OnceLock;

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

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ResolvedHook {
    pub ps_vtable_slot_rva: usize,
    pub fn_anim_get_rva: usize,
    pub fn_anim_set_rva: usize,
    pub fn_get_category_rva: usize,
    pub fn_is_valid_entry_rva: usize,
    pub fn_is_scroll_idle_rva: usize,
    pub fn_update_guide_rva: usize,
    pub fn_jump_to_rva: usize,

    pub off_ps_cur_state: usize,
    pub off_ps_next_state: usize,
    pub off_ps_is_paused: usize,
    pub off_ps_music_obj: usize,
    pub off_mo_impl: usize,

    pub off_impl_cur_state: usize,
    pub off_impl_next_state: usize,
    pub off_impl_enter_anim: usize,
    pub off_impl_cur_cat_tab: usize,
    pub off_impl_cur_music_idx: usize,
    pub off_impl_center_entry: usize,
    pub off_impl_cat_list: usize,
    pub off_impl_vis_begin: usize,
    pub off_impl_vis_end: usize,
    pub off_impl_scroll_anim: usize,
    pub off_impl_cur_diff: usize,
    pub off_impl_is_locked: usize,
    pub off_impl_detail_synced: usize,
    pub off_impl_delay_countdown: usize,
    pub impl_size: usize,

    pub off_cat_begin: usize,
    pub off_cat_end: usize,
    pub music_entry_stride: usize,
    pub off_entry_music_id: usize,
    pub off_entry_is_hidden: usize,
}

#[derive(Clone)]
struct SectionSlice<'a> {
    name: [u8; 8],
    va_start: usize,
    bytes: Cow<'a, [u8]>,
}

pub struct PeView<'a> {
    pub image_base: usize,
    pub size_of_image: usize,
    sections: Vec<SectionSlice<'a>>,
}

fn is_readable_protect(protect: u32) -> bool {
    (protect & PAGE_GUARD) == 0
        && matches!(
            protect & 0xFF,
            PAGE_READONLY
                | PAGE_READWRITE
                | PAGE_WRITECOPY
                | PAGE_EXECUTE_READ
                | PAGE_EXECUTE_READWRITE
                | PAGE_EXECUTE_WRITECOPY
        )
}

unsafe fn copy_mapped_range(base: usize, len: usize) -> Option<Vec<u8>> {
    if base < MIN_VALID_ADDR || len == 0 {
        return None;
    }
    let end = base.checked_add(len)?;
    let mut out = Vec::new();
    out.try_reserve_exact(len).ok()?;
    out.resize(len, 0);

    let mut cur = base;
    let mut dst_off = 0usize;
    while cur < end {
        let mut mbi = MEMORY_BASIC_INFORMATION::default();
        if VirtualQuery(
            cur as *const c_void,
            &mut mbi,
            size_of::<MEMORY_BASIC_INFORMATION>(),
        ) == 0
        {
            return None;
        }
        if mbi.State != MEM_COMMIT || !is_readable_protect(mbi.Protect) || mbi.RegionSize == 0 {
            return None;
        }
        let region_end = (mbi.BaseAddress as usize).checked_add(mbi.RegionSize)?;
        if region_end <= cur {
            return None;
        }
        let chunk = (end - cur).min(region_end - cur);
        core::ptr::copy_nonoverlapping(cur as *const u8, out.as_mut_ptr().add(dst_off), chunk);
        cur += chunk;
        dst_off += chunk;
    }
    Some(out)
}

fn read_struct_from_slice<T: Copy>(buf: &[u8], off: usize) -> Option<T> {
    let end = off.checked_add(size_of::<T>())?;
    if end > buf.len() {
        return None;
    }
    Some(unsafe { core::ptr::read_unaligned(buf.as_ptr().add(off) as *const T) })
}

fn parse_pe_headers(hdr: &[u8], backing_len: usize, is_mapped: bool) -> Option<(usize, usize, usize, usize)> {
    let dos: IMAGE_DOS_HEADER = read_struct_from_slice(hdr, 0)?;
    if dos.e_magic != IMAGE_DOS_SIGNATURE {
        return None;
    }
    if dos.e_lfanew <= 0 || (dos.e_lfanew as usize) >= 0x10000 {
        return None;
    }
    let e_lfanew = dos.e_lfanew as usize;
    let nt: IMAGE_NT_HEADERS32 = read_struct_from_slice(hdr, e_lfanew)?;
    if nt.Signature != IMAGE_NT_SIGNATURE {
        return None;
    }
    if nt.FileHeader.Machine != IMAGE_FILE_MACHINE_I386 {
        return None;
    }
    if nt.OptionalHeader.Magic != IMAGE_NT_OPTIONAL_HDR32_MAGIC {
        return None;
    }
    let opt_sz = nt.FileHeader.SizeOfOptionalHeader as usize;
    if opt_sz < size_of::<IMAGE_OPTIONAL_HEADER32>() {
        return None;
    }
    let nsec = nt.FileHeader.NumberOfSections as usize;
    if !(1..=64).contains(&nsec) {
        return None;
    }
    let img_sz = nt.OptionalHeader.SizeOfImage as usize;
    if !(0x2000..=0x4000_0000).contains(&img_sz) {
        return None;
    }
    let sec_off = e_lfanew
        .checked_add(4)?
        .checked_add(size_of::<IMAGE_FILE_HEADER>())?
        .checked_add(opt_sz)?;
    let sec_end = sec_off.checked_add(nsec.checked_mul(size_of::<IMAGE_SECTION_HEADER>())?)?;
    let limit = if is_mapped { img_sz } else { backing_len };
    if sec_end > limit {
        return None;
    }
    Some((nt.OptionalHeader.ImageBase as usize, img_sz, sec_off, nsec))
}

impl<'a> PeView<'a> {
    pub unsafe fn from_mapped_module(exe_base: usize) -> Option<PeView<'static>> {
        if exe_base < MIN_VALID_ADDR {
            return None;
        }
        // Snapshot headers and read-needed sections into owned buffers after VirtualQuery
        // so concurrent game writes or unmapped section gaps never cause UB or SEH crashes.
        let hdr_buf = copy_mapped_range(exe_base, 0x1000)?;
        let (_, img_sz, sec_off, nsec) = parse_pe_headers(&hdr_buf, hdr_buf.len(), false)?;

        let mut sections = Vec::with_capacity(3);
        for i in 0..nsec {
            let sh: IMAGE_SECTION_HEADER =
                read_struct_from_slice(&hdr_buf, sec_off + i * size_of::<IMAGE_SECTION_HEADER>())?;
            let trimmed = match sh.Name.iter().position(|&b| b == 0) {
                Some(idx) => &sh.Name[..idx],
                None => &sh.Name[..],
            };
            if trimmed != b".text" && trimmed != b".rdata" && trimmed != b".data" {
                continue;
            }
            let rva = sh.VirtualAddress as usize;
            let vsz = sh.VirtualSize as usize;
            let raw_sz = sh.SizeOfRawData as usize;
            let primary_span = if vsz != 0 { vsz } else { raw_sz };
            if primary_span == 0 {
                continue;
            }
            let end = rva.checked_add(primary_span)?;
            if end > img_sz {
                return None;
            }
            let va_start = exe_base.checked_add(rva)?;
            let copied = copy_mapped_range(va_start, primary_span).or_else(|| {
                let fallback = vsz.min(raw_sz);
                if fallback > 0 && fallback < primary_span {
                    copy_mapped_range(va_start, fallback)
                } else {
                    None
                }
            })?;
            sections.push(SectionSlice {
                name: sh.Name,
                va_start,
                bytes: Cow::Owned(copied),
            });
        }
        Some(PeView {
            image_base: exe_base,
            size_of_image: img_sz,
            sections,
        })
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn from_file_bytes(bytes: &'a [u8]) -> Option<Self> {
        let (image_base, img_sz, sec_off, nsec) = parse_pe_headers(bytes, bytes.len(), false)?;
        let mut sections = Vec::with_capacity(nsec);
        for i in 0..nsec {
            let sh: IMAGE_SECTION_HEADER =
                read_struct_from_slice(bytes, sec_off + i * size_of::<IMAGE_SECTION_HEADER>())?;
            let rva = sh.VirtualAddress as usize;
            let raw_ptr = sh.PointerToRawData as usize;
            let raw_sz = sh.SizeOfRawData as usize;
            let raw_end = raw_ptr.checked_add(raw_sz)?;
            if raw_end > bytes.len() {
                return None;
            }
            let vsz = sh.VirtualSize as usize;
            let mapped_span = vsz.max(raw_sz);
            if rva.checked_add(mapped_span)? > img_sz {
                return None;
            }
            let usable = if vsz != 0 { vsz.min(raw_sz) } else { raw_sz };
            let va_start = image_base.checked_add(rva)?;
            sections.push(SectionSlice {
                name: sh.Name,
                va_start,
                bytes: Cow::Borrowed(&bytes[raw_ptr..raw_ptr + usable]),
            });
        }
        Some(Self {
            image_base,
            size_of_image: img_sz,
            sections,
        })
    }

    fn section_by_name(&self, name: &[u8]) -> Option<(usize, &[u8])> {
        for sec in &self.sections {
            let trimmed = match sec.name.iter().position(|&b| b == 0) {
                Some(idx) => &sec.name[..idx],
                None => &sec.name[..],
            };
            if trimmed == name {
                return Some((sec.va_start, sec.bytes.as_ref()));
            }
        }
        None
    }

    fn section_containing(&self, va: usize, len: usize) -> Option<&[u8]> {
        let end_va = va.checked_add(len)?;
        for sec in &self.sections {
            let sec_end = sec.va_start.checked_add(sec.bytes.len())?;
            if va >= sec.va_start && end_va <= sec_end {
                let off = va - sec.va_start;
                return Some(&sec.bytes[off..off + len]);
            }
        }
        None
    }

    fn read_slice(&self, va: usize, len: usize) -> Option<&[u8]> {
        self.section_containing(va, len)
    }

    fn read_u32(&self, va: usize) -> Option<u32> {
        let s = self.read_slice(va, 4)?;
        Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }

    fn in_section(&self, name: &[u8], va: usize) -> bool {
        if let Some((start, bytes)) = self.section_by_name(name) {
            if let Some(end) = start.checked_add(bytes.len()) {
                return va >= start && va < end;
            }
        }
        false
    }

    fn in_text(&self, va: usize) -> bool {
        self.in_section(b".text", va)
    }

    fn follow_jmp(&self, va: usize) -> Option<usize> {
        let b = self.read_slice(va, 5)?;
        if b[0] == 0xE9 {
            let rel = i32::from_le_bytes([b[1], b[2], b[3], b[4]]);
            let tgt = va.wrapping_add(5).wrapping_add(rel as isize as usize);
            if self.in_text(tgt) {
                return Some(tgt);
            }
            return None;
        }
        if self.in_text(va) {
            Some(va)
        } else {
            None
        }
    }

    fn find_rtti_vtable(&self, mangled_name_nul: &[u8]) -> Option<usize> {
        let (rdata_start, rdata_bytes) = self.section_by_name(b".rdata")?;

        let mut name_va: Option<usize> = None;
        for sec_name in [b".data".as_slice(), b".rdata".as_slice()] {
            if let Some((va, bytes)) = self.section_by_name(sec_name) {
                if let Some(pos) = find_subslice(bytes, mangled_name_nul) {
                    name_va = va.checked_add(pos);
                    break;
                }
            }
        }
        let td_va = name_va?.checked_sub(8)?;
        let td_u32 = u32::try_from(td_va).ok()?;
        let mut col_pat = [0u8; 16];
        col_pat[12..16].copy_from_slice(&td_u32.to_le_bytes());

        let mut found_vtable: Option<usize> = None;
        let mut off = 0usize;
        while off + 16 <= rdata_bytes.len() {
            if rdata_bytes[off..off + 16] == col_pat {
                let col_va = rdata_start.checked_add(off)?;
                if let Ok(col_u32) = u32::try_from(col_va) {
                    let ref_bytes = col_u32.to_le_bytes();
                    let mut roff = 0usize;
                    while roff + 4 <= rdata_bytes.len() {
                        if rdata_bytes[roff..roff + 4] == ref_bytes {
                            if let Some(vt_va) = rdata_start.checked_add(roff + 4) {
                                if self.read_slice(vt_va, 20).is_some() {
                                    let slot0 = self.read_u32(vt_va)? as usize;
                                    if slot0 >= MIN_VALID_ADDR {
                                        if found_vtable.is_some() && found_vtable != Some(vt_va) {
                                            return None;
                                        }
                                        found_vtable = Some(vt_va);
                                    }
                                }
                            }
                        }
                        roff += 4;
                    }
                }
            }
            off += 4;
        }
        found_vtable
    }
}

fn find_subslice(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

fn scan_pattern(hay: &[u8], base_va: usize, pat: &[Option<u8>]) -> Vec<usize> {
    let mut out = Vec::new();
    if pat.is_empty() || hay.len() < pat.len() {
        return out;
    }
    let first_fixed = pat.iter().position(|x| x.is_some());
    let Some(anchor_idx) = first_fixed else {
        return out;
    };
    let anchor_byte = pat[anchor_idx].unwrap();
    let max_i = hay.len() - pat.len();
    let mut i = 0usize;
    while i <= max_i {
        if hay[i + anchor_idx] != anchor_byte {
            i += 1;
            continue;
        }
        let mut matched = true;
        for (k, &expect) in pat.iter().enumerate() {
            if let Some(b) = expect {
                if hay[i + k] != b {
                    matched = false;
                    break;
                }
            }
        }
        if matched {
            if let Some(va) = base_va.checked_add(i) {
                out.push(va);
            }
        }
        i += 1;
    }
    out
}

fn scan_unique(hay: &[u8], base_va: usize, pat: &[Option<u8>]) -> Option<usize> {
    let hits = scan_pattern(hay, base_va, pat);
    if hits.len() == 1 {
        Some(hits[0])
    } else {
        None
    }
}

fn rd_u32_le(b: &[u8], off: usize) -> Option<usize> {
    let s = b.get(off..off + 4)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as usize)
}

pub fn resolve_hook(view: &PeView<'_>) -> Option<ResolvedHook> {
    let (text_va, text_bytes) = view.section_by_name(b".text")?;
    let text_end = text_va.checked_add(text_bytes.len())?;

    // 1. PlaySelect RTTI vtable + PlaySelect::Update body -> off_ps_music_obj
    let ps_vt = view.find_rtti_vtable(b".?AVPlaySelect@projGame@@\0")?;
    let ps_vtable_slot_rva = ps_vt.checked_sub(view.image_base)?;
    let ps_slot0 = view.read_u32(ps_vt)? as usize;
    if ps_slot0 < MIN_VALID_ADDR {
        return None;
    }

    const PAT_PS_UPDATE: &[Option<u8>] = &[
        Some(0x57), Some(0x8b), Some(0xf9), Some(0x8b), Some(0x4f), Some(0x68), Some(0x8b), Some(0x01),
        Some(0xff), Some(0x50), Some(0x10), Some(0x8b), Some(0x4f), None,       Some(0x8b), Some(0x01),
        Some(0xff), Some(0x50), Some(0x10),
    ];
    let off_ps_music_obj = if view.in_text(ps_slot0) {
        let upd_va = view.follow_jmp(ps_slot0)?;
        let upd_b = view.read_slice(upd_va, PAT_PS_UPDATE.len())?;
        if scan_pattern(upd_b, upd_va, PAT_PS_UPDATE).len() != 1 {
            return None;
        }
        upd_b[13] as usize
    } else {
        // Already hooked by an earlier mod: verify original body exists and agrees on offset.
        let hits = scan_pattern(text_bytes, text_va, PAT_PS_UPDATE);
        if hits.is_empty() {
            return None;
        }
        let first_off = view.read_slice(hits[0], PAT_PS_UPDATE.len())?[13] as usize;
        for &h in &hits[1..] {
            if view.read_slice(h, PAT_PS_UPDATE.len())?[13] as usize != first_off {
                return None;
            }
        }
        first_off
    };
    if !(0x20..=0x200).contains(&off_ps_music_obj) || off_ps_music_obj % 4 != 0 {
        return None;
    }

    // 2. PlaySelectMusicObject RTTI vtable[4] -> off_mo_impl
    let mo_vt = view.find_rtti_vtable(b".?AVPlaySelectMusicObject@projView@@\0")?;
    let mo_slot4 = view.read_u32(mo_vt.checked_add(16)?)? as usize;
    let mo4_va = view.follow_jmp(mo_slot4)?;
    let mo4_b = view.read_slice(mo4_va, 4)?;
    if mo4_b[0] != 0x8b || mo4_b[1] != 0x49 || mo4_b[3] != 0xe9 {
        return None;
    }
    let off_mo_impl = mo4_b[2] as usize;
    if off_mo_impl > 0x40 || off_mo_impl % 4 != 0 {
        return None;
    }

    // 3. PlaySelectMusicObject::Impl RTTI vtable[0] & vtable[2] -> off_ps_is_paused & impl_size
    // Note: PlaySelect and PlaySelectMusicObject::Impl share the common base Process/Task `is_paused` field offset.
    let impl_vt = view.find_rtti_vtable(b".?AVImpl@PlaySelectMusicObject@projView@@\0")?;
    let impl_slot0 = view.read_u32(impl_vt)? as usize;
    let impl0_va = view.follow_jmp(impl_slot0)?;
    let impl0_b = view.read_slice(impl0_va, 9)?;
    const PAT_IMPL0: &[Option<u8>] = &[
        Some(0x56), Some(0x8b), Some(0xf1), Some(0x80), Some(0x7e), None, Some(0x00), Some(0x75), Some(0x1d),
    ];
    if scan_pattern(impl0_b, impl0_va, PAT_IMPL0).len() != 1 {
        return None;
    }
    let off_ps_is_paused = impl0_b[5] as usize;
    if !(0x10..=0x100).contains(&off_ps_is_paused) {
        return None;
    }

    let impl_slot2 = view.read_u32(impl_vt.checked_add(8)?)? as usize;
    let impl_sdd_va = view.follow_jmp(impl_slot2)?;
    let impl_sdd_b = view.read_slice(impl_sdd_va, 20)?;
    const PAT_IMPL_SDD: &[Option<u8>] = &[
        Some(0x56), Some(0x8b), Some(0xf1), Some(0xe8), None, None, None, None,
        Some(0xf6), Some(0x44), Some(0x24), Some(0x08), Some(0x01), Some(0x74), Some(0x0e), Some(0x68),
        None, None, None, None,
    ];
    if scan_pattern(impl_sdd_b, impl_sdd_va, PAT_IMPL_SDD).len() != 1 {
        return None;
    }
    let impl_size = rd_u32_le(impl_sdd_b, 16)?;
    if !(0x800..=0x4000).contains(&impl_size) || impl_size % 4 != 0 {
        return None;
    }

    // 4. Seven helper functions in .text
    const PAT_ANIM_GET: &[Option<u8>] = &[
        Some(0x8b), Some(0x41), Some(0x1c), Some(0xc3), Some(0xcc), Some(0xcc), Some(0xcc), Some(0xcc),
        Some(0xcc), Some(0xcc), Some(0xcc), Some(0xcc), Some(0xcc), Some(0xcc), Some(0xcc), Some(0xcc),
        Some(0x8b), Some(0x41), Some(0x24), Some(0xc3),
    ];
    let fn_anim_get_va = scan_unique(text_bytes, text_va, PAT_ANIM_GET)?;

    const PAT_ANIM_SET: &[Option<u8>] = &[
        Some(0x8b), Some(0x44), Some(0x24), Some(0x04), Some(0xc7), Some(0x41), Some(0x20), Some(0x00),
        Some(0x00), Some(0x00), Some(0x00), Some(0x89), Some(0x41), Some(0x1c), Some(0xc7), Some(0x41),
        Some(0x44), Some(0xff), Some(0xff), Some(0xff), Some(0xff), Some(0xc2), Some(0x04), Some(0x00),
    ];
    let fn_anim_set_va = scan_unique(text_bytes, text_va, PAT_ANIM_SET)?;

    const PAT_GET_CATEGORY: &[Option<u8>] = &[
        Some(0x55), Some(0x8b), Some(0xec), Some(0x6a), Some(0xff), Some(0x68), None, None, None, None,
        Some(0x64), Some(0xa1), Some(0x00), Some(0x00), Some(0x00), Some(0x00), Some(0x50), Some(0x56),
        Some(0xa1), None, None, None, None, Some(0x33), Some(0xc5), Some(0x50), Some(0x8d), Some(0x45),
        Some(0xf4), Some(0x64), Some(0xa3), Some(0x00), Some(0x00), Some(0x00), Some(0x00), Some(0x8b),
        Some(0x31), Some(0xb8), Some(0xe9), Some(0xa2), Some(0x8b), Some(0x2e), Some(0x8b), Some(0x49),
        Some(0x04), Some(0x2b), Some(0xce),
    ];
    let fn_get_category_va = scan_unique(text_bytes, text_va, PAT_GET_CATEGORY)?;
    let get_cat_tail = view.read_slice(fn_get_category_va.checked_add(48)?, 36)?;
    if find_subslice(get_cat_tail, &[0x6b, 0xc1, 0x2c]).is_none() {
        return None;
    }

    const PAT_IS_VALID_ENTRY: &[Option<u8>] = &[
        Some(0x53), Some(0x56), Some(0x8b), Some(0xf1), Some(0x32), Some(0xdb), Some(0x8b), Some(0x06),
        Some(0xc1), Some(0xe8), Some(0x1f), Some(0x34), Some(0x01), Some(0x3c), Some(0x01), Some(0x75),
        Some(0x45), Some(0xe8), None, None, None, None, Some(0x38), Some(0x46), Some(0x04), Some(0x73),
        Some(0x3b), Some(0xe8), None, None, None, None, Some(0x38), Some(0x46), Some(0x05), Some(0x73),
        Some(0x31), Some(0xe8), None, None, None, None, Some(0x38), Some(0x46), Some(0x06), Some(0x73),
        Some(0x27),
    ];
    let fn_is_valid_entry_va = scan_unique(text_bytes, text_va, PAT_IS_VALID_ENTRY)?;

    const PAT_UPDATE_GUIDE: &[Option<u8>] = &[
        Some(0x51), Some(0x56), Some(0x8b), Some(0xf1), Some(0x57), Some(0x33), Some(0xff), Some(0x57),
        Some(0x8b), Some(0x86), None, None, Some(0x00), Some(0x00),
        Some(0x2b), Some(0x86), None, None, Some(0x00), Some(0x00),
        Some(0xff), Some(0xb6), None, None, Some(0x00), Some(0x00),
        Some(0xc1), Some(0xf8), Some(0x02), Some(0x50), Some(0xe8), None, None, None, None,
    ];
    let fn_update_guide_va = scan_unique(text_bytes, text_va, PAT_UPDATE_GUIDE)?;
    let ug_b = view.read_slice(fn_update_guide_va, 36)?;
    let off_impl_vis_end = rd_u32_le(ug_b, 10)?;
    let off_impl_vis_begin = rd_u32_le(ug_b, 16)?;
    let off_impl_cur_cat_tab = rd_u32_le(ug_b, 22)?;
    if off_impl_vis_end != off_impl_vis_begin.checked_add(4)? {
        return None;
    }

    const PAT_JUMP_TO: &[Option<u8>] = &[
        Some(0x56), Some(0xff), Some(0x74), Some(0x24), Some(0x10), Some(0x8b), Some(0xf1), Some(0xff),
        Some(0x74), Some(0x24), Some(0x10), Some(0xe8), None, None, None, None,
        Some(0x6a), Some(0x01), Some(0x8b), Some(0xce), Some(0xe8), None, None, None, None,
        Some(0xff), Some(0x74), Some(0x24), Some(0x08), Some(0x8b), Some(0xce), Some(0xe8), None, None, None, None,
        Some(0x8b), Some(0xce), Some(0xe8), None, None, None, None,
        Some(0x5e), Some(0xc2), Some(0x0c), Some(0x00),
    ];
    let jt_hits: Vec<usize> = scan_pattern(text_bytes, text_va, PAT_JUMP_TO)
        .into_iter()
        .filter(|&a| a < fn_update_guide_va && fn_update_guide_va - a <= 0x8000)
        .collect();
    if jt_hits.len() != 1 {
        return None;
    }
    let fn_jump_to_va = jt_hits[0];

    const PAT_IS_SCROLL_IDLE: &[Option<u8>] = &[
        Some(0x8b), Some(0x49), Some(0x68), Some(0x53), Some(0x56), Some(0x32), Some(0xdb),
        Some(0xe8), None, None, None, None, Some(0x8b), Some(0xf0),
        Some(0x68), Some(0x00), Some(0x3c), Some(0x0f), Some(0x01),
        Some(0x68), Some(0x00), Some(0x00), Some(0x0f), Some(0x01),
        Some(0x8b), Some(0xce), Some(0xe8), None, None, None, None,
        Some(0x3c), Some(0x01), Some(0x75), Some(0x23),
        Some(0x68), Some(0x00), Some(0x40), Some(0x0f), Some(0x01),
        Some(0x68), Some(0x00), Some(0x00), Some(0x0f), Some(0x01),
    ];
    let si_hits: Vec<usize> = scan_pattern(text_bytes, text_va, PAT_IS_SCROLL_IDLE)
        .into_iter()
        .filter(|&a| a > fn_jump_to_va && a - fn_jump_to_va <= 0x2000)
        .collect();
    if si_hits.len() != 1 {
        return None;
    }
    let fn_is_scroll_idle_va = si_hits[0];

    // 5. JumpTo's 1st callee -> STRIDE, CAT_LIST, CUR_MUSIC_IDX, CENTER_ENTRY
    let c1_call_va = fn_jump_to_va.checked_add(0x0b)?;
    let c1_call_b = view.read_slice(c1_call_va, 5)?;
    if c1_call_b[0] != 0xE8 {
        return None;
    }
    let c1_rel = i32::from_le_bytes([c1_call_b[1], c1_call_b[2], c1_call_b[3], c1_call_b[4]]);
    let c1_raw = c1_call_va.wrapping_add(5).wrapping_add(c1_rel as isize as usize);
    let c1_va = view.follow_jmp(c1_raw)?;
    let c1_len = text_end.saturating_sub(c1_va).min(1200);
    if c1_len < 512 {
        return None;
    }
    let c1_b = view.read_slice(c1_va, c1_len)?;

    const PAT_STRIDE: &[Option<u8>] = &[
        Some(0x81), Some(0xc6), None, None, Some(0x00), Some(0x00), Some(0x3b), Some(0xf7), Some(0x75), Some(0xef),
    ];
    let stride_va = scan_unique(c1_b, c1_va, PAT_STRIDE)?;
    let music_entry_stride = rd_u32_le(c1_b, stride_va - c1_va + 2)?;
    if !(0x80..=0x400).contains(&music_entry_stride) || music_entry_stride % 4 != 0 {
        return None;
    }

    const PAT_CAT_LIST: &[Option<u8>] = &[
        Some(0x8d), Some(0xba), None, None, Some(0x00), Some(0x00), Some(0x56), Some(0x8b), Some(0xcf), Some(0xe8),
    ];
    let cat_va = scan_unique(c1_b, c1_va, PAT_CAT_LIST)?;
    let off_impl_cat_list = rd_u32_le(c1_b, cat_va - c1_va + 2)?;

    const PAT_CUR_IDX: &[Option<u8>] = &[
        Some(0x89), Some(0x81), None, None, Some(0x00), Some(0x00),
        Some(0x89), Some(0x99), None, None, Some(0x00), Some(0x00),
    ];
    let idx_va = scan_unique(c1_b, c1_va, PAT_CUR_IDX)?;
    let cur_cat_tab_2 = rd_u32_le(c1_b, idx_va - c1_va + 2)?;
    let off_impl_cur_music_idx = rd_u32_le(c1_b, idx_va - c1_va + 8)?;
    if cur_cat_tab_2 != off_impl_cur_cat_tab {
        return None;
    }

    const PAT_CENTER_ENTRY: &[Option<u8>] = &[
        Some(0x8b), Some(0x4b), Some(0x68), Some(0x8d), Some(0x83), None, None, Some(0x00), Some(0x00),
        Some(0x6a), Some(0x00), Some(0x50), Some(0xe8),
    ];
    let center_va = scan_unique(c1_b, c1_va, PAT_CENTER_ENTRY)?;
    let off_impl_center_entry = rd_u32_le(c1_b, center_va - c1_va + 5)?;

    // 6. Impl ctor -> DELAY_COUNTDOWN, SCROLL_ANIM, ENTER_ANIM; nearby method -> DETAIL_SYNCED
    let ctor_win_start = fn_jump_to_va.saturating_sub(0x4000).max(text_va);
    let ctor_win_len = fn_jump_to_va.checked_sub(ctor_win_start)?;
    let ctor_win_b = view.read_slice(ctor_win_start, ctor_win_len)?;
    const PAT_IMPL_CTOR: &[Option<u8>] = &[
        Some(0xc7), Some(0x87), None, None, Some(0x00), Some(0x00), Some(0x00), Some(0x00), Some(0x00), Some(0x00),
        Some(0xe8), None, None, None, None,
        Some(0x6a), Some(0x00), Some(0x8d), Some(0x8f), None, None, Some(0x00), Some(0x00), Some(0xe8),
    ];
    let ctor_va = scan_unique(ctor_win_b, ctor_win_start, PAT_IMPL_CTOR)?;
    let ctor_off = ctor_va - ctor_win_start;
    let off_impl_delay_countdown = rd_u32_le(ctor_win_b, ctor_off + 2)?;
    let off_impl_scroll_anim = rd_u32_le(ctor_win_b, ctor_off + 19)?;
    if off_impl_delay_countdown.checked_add(4)? != impl_size {
        return None;
    }

    let off_impl_enter_anim = off_impl_cur_cat_tab.checked_sub(0x70)?;
    let ctor_pre_start = ctor_off.saturating_sub(0x350);
    let ctor_pre = &ctor_win_b[ctor_pre_start..ctor_off];
    let enter_found = if off_impl_enter_anim < 0x80 {
        find_subslice(ctor_pre, &[0x8d, 0x4f, off_impl_enter_anim as u8]).is_some()
    } else {
        let le = (off_impl_enter_anim as u32).to_le_bytes();
        find_subslice(ctor_pre, &[0x8d, 0x8f, le[0], le[1], le[2], le[3]]).is_some()
    };
    if !enter_found {
        return None;
    }

    let post_win_len = text_end.saturating_sub(fn_jump_to_va).min(0x6000);
    let post_win_b = view.read_slice(fn_jump_to_va, post_win_len)?;
    const PAT_DETAIL_SYNCED: &[Option<u8>] = &[
        Some(0xb9), Some(0x03), Some(0x00), Some(0x00), Some(0x00),
        Some(0x53), Some(0x8a), Some(0x5c), Some(0x24), Some(0x14),
        Some(0xb8), Some(0x02), Some(0x00), Some(0x00), Some(0x00),
        Some(0x84), Some(0xdb),
        Some(0xc6), Some(0x86), None, None, Some(0x00), Some(0x00), Some(0x00),
        Some(0x0f), Some(0x44), Some(0xc1),
    ];
    let det_va = scan_unique(post_win_b, fn_jump_to_va, PAT_DETAIL_SYNCED)?;
    let off_impl_detail_synced = rd_u32_le(post_win_b, det_va - fn_jump_to_va + 19)?;
    if off_impl_detail_synced != off_impl_scroll_anim.checked_add(0xaa)? {
        return None;
    }
    let off_impl_is_locked = off_impl_detail_synced.checked_sub(2)?;
    let off_impl_cur_diff = off_impl_detail_synced.checked_sub(0x28)?;

    // 7. Cross-validation invariants
    if off_impl_cat_list.checked_add(0x0c)? != off_impl_vis_begin {
        return None;
    }
    if off_impl_vis_begin.checked_add(4)? != off_impl_vis_end {
        return None;
    }
    if off_impl_vis_end.checked_add(8)? != off_impl_scroll_anim {
        return None;
    }
    if off_impl_cur_cat_tab.checked_add(4)? != off_impl_cur_music_idx {
        return None;
    }
    if off_impl_enter_anim < 0x68 || off_impl_enter_anim >= off_impl_cur_cat_tab {
        return None;
    }
    if off_impl_center_entry <= off_impl_cur_music_idx
        || off_impl_center_entry.checked_add(music_entry_stride)? > off_impl_cat_list
    {
        return None;
    }
    if off_impl_cur_diff <= off_impl_scroll_anim
        || off_impl_is_locked <= off_impl_cur_diff
        || off_impl_detail_synced >= off_impl_delay_countdown
    {
        return None;
    }

    let rva_of = |va: usize| -> Option<usize> {
        let rva = va.checked_sub(view.image_base)?;
        if rva + 1 <= view.size_of_image {
            Some(rva)
        } else {
            None
        }
    };

    Some(ResolvedHook {
        ps_vtable_slot_rva,
        fn_anim_get_rva: rva_of(fn_anim_get_va)?,
        fn_anim_set_rva: rva_of(fn_anim_set_va)?,
        fn_get_category_rva: rva_of(fn_get_category_va)?,
        fn_is_valid_entry_rva: rva_of(fn_is_valid_entry_va)?,
        fn_is_scroll_idle_rva: rva_of(fn_is_scroll_idle_va)?,
        fn_update_guide_rva: rva_of(fn_update_guide_va)?,
        fn_jump_to_rva: rva_of(fn_jump_to_va)?,

        off_ps_cur_state: 0x10,
        off_ps_next_state: 0x14,
        off_ps_is_paused,
        off_ps_music_obj,
        off_mo_impl,

        off_impl_cur_state: 0x10,
        off_impl_next_state: 0x14,
        off_impl_enter_anim,
        off_impl_cur_cat_tab,
        off_impl_cur_music_idx,
        off_impl_center_entry,
        off_impl_cat_list,
        off_impl_vis_begin,
        off_impl_vis_end,
        off_impl_scroll_anim,
        off_impl_cur_diff,
        off_impl_is_locked,
        off_impl_detail_synced,
        off_impl_delay_countdown,
        impl_size,

        off_cat_begin: 0x20,
        off_cat_end: 0x24,
        music_entry_stride,
        off_entry_music_id: 0x00,
        off_entry_is_hidden: 0x7c,
    })
}

static EXE_BASE: AtomicUsize = AtomicUsize::new(0);
static ORIG_PLAY_SELECT_UPDATE: AtomicUsize = AtomicUsize::new(0);
static RESOLVED: OnceLock<ResolvedHook> = OnceLock::new();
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

pub fn resolved_summary() -> Option<String> {
    if !is_hook_installed() {
        return None;
    }
    let r = RESOLVED.get()?;
    Some(format!(
        "vt=0x{:x} impl=0x{:x} tab=0x{:x} vis=0x{:x} stride=0x{:x}",
        r.ps_vtable_slot_rva,
        r.impl_size,
        r.off_impl_cur_cat_tab,
        r.off_impl_vis_begin,
        r.music_entry_stride
    ))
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

unsafe fn get_tab_entry_count(r: &ResolvedHook, impl_ptr: *mut c_void, cat_id: u32) -> u32 {
    let fn_get_cat: FnGetCategory = core::mem::transmute(rva_addr(r.fn_get_category_rva));
    let cat_list = (impl_ptr as usize + r.off_impl_cat_list) as *mut c_void;
    let cat = fn_get_cat(cat_list, cat_id);
    if (cat as usize) < MIN_VALID_ADDR {
        return 0;
    }
    let begin = rd_usize(cat as usize + r.off_cat_begin);
    let end = rd_usize(cat as usize + r.off_cat_end);
    if begin < MIN_VALID_ADDR || end <= begin {
        return 0;
    }
    let count = (end - begin) / r.music_entry_stride;
    if count > MAX_TAB_ENTRIES {
        return 0;
    }
    count as u32
}

unsafe fn find_music_in_tab(
    r: &ResolvedHook,
    impl_ptr: *mut c_void,
    cat_id: u32,
    target_id: i32,
) -> Option<u32> {
    let fn_get_cat: FnGetCategory = core::mem::transmute(rva_addr(r.fn_get_category_rva));
    let fn_is_valid: FnIsValidEntry = core::mem::transmute(rva_addr(r.fn_is_valid_entry_rva));

    let cat_list = (impl_ptr as usize + r.off_impl_cat_list) as *mut c_void;
    let cat = fn_get_cat(cat_list, cat_id);
    if (cat as usize) < MIN_VALID_ADDR {
        return None;
    }
    let begin = rd_usize(cat as usize + r.off_cat_begin);
    let end = rd_usize(cat as usize + r.off_cat_end);
    if begin < MIN_VALID_ADDR || end <= begin {
        return None;
    }

    let count = (end - begin) / r.music_entry_stride;
    if count > MAX_TAB_ENTRIES {
        return None;
    }
    for i in 0..count as u32 {
        let entry = begin + (i as usize) * r.music_entry_stride;
        if rd_i32(entry + r.off_entry_music_id) != target_id {
            continue;
        }
        if rd_u8(entry + r.off_entry_is_hidden) != 0 {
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
    r: &ResolvedHook,
    impl_ptr: *mut c_void,
    target_id: i32,
    cur_tab: u32,
) -> Option<(u32, u32)> {
    let vis_begin = rd_usize(impl_ptr as usize + r.off_impl_vis_begin) as *const u32;
    let vis_end = rd_usize(impl_ptr as usize + r.off_impl_vis_end) as *const u32;
    if (vis_begin as usize) < MIN_VALID_ADDR || (vis_end as usize) < MIN_VALID_ADDR || vis_end <= vis_begin {
        return None;
    }

    let num_tabs = ((vis_end as usize - vis_begin as usize) / core::mem::size_of::<u32>()) as u32;
    if num_tabs == 0 || num_tabs > 128 {
        return None;
    }

    if cur_tab < num_tabs {
        if let Some(idx) = find_music_in_tab(r, impl_ptr, *vis_begin.add(cur_tab as usize), target_id) {
            return Some((cur_tab, idx));
        }
    }

    let mut largest_tab = 0u32;
    let mut largest_count = 0u32;
    for t in 0..num_tabs {
        let cnt = get_tab_entry_count(r, impl_ptr, *vis_begin.add(t as usize));
        if cnt > largest_count {
            largest_count = cnt;
            largest_tab = t;
        }
    }
    if largest_tab != cur_tab && largest_count > 0 {
        if let Some(idx) =
            find_music_in_tab(r, impl_ptr, *vis_begin.add(largest_tab as usize), target_id)
        {
            return Some((largest_tab, idx));
        }
    }

    for t in 0..num_tabs {
        if t == cur_tab || t == largest_tab {
            continue;
        }
        if let Some(idx) = find_music_in_tab(r, impl_ptr, *vis_begin.add(t as usize), target_id) {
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
            if let (Some(rt), Some(r)) = (runtime(), RESOLVED.get()) {
                let fn_anim_get: FnAnimGet = core::mem::transmute(rva_addr(r.fn_anim_get_rva));
                let fn_anim_set: FnAnimSet = core::mem::transmute(rva_addr(r.fn_anim_set_rva));
                let fn_is_scroll_idle: FnIsScrollIdle =
                    core::mem::transmute(rva_addr(r.fn_is_scroll_idle_rva));
                let fn_update_guide: FnUpdateGuide =
                    core::mem::transmute(rva_addr(r.fn_update_guide_rva));
                let fn_jump_to: FnJumpTo = core::mem::transmute(rva_addr(r.fn_jump_to_rva));

                let ps = play_select as usize;
                let ps_state = rd_i32(ps + r.off_ps_cur_state);
                let ps_next = rd_i32(ps + r.off_ps_next_state);
                let ps_paused = rd_u8(ps + r.off_ps_is_paused);
                let music_obj = rd_usize(ps + r.off_ps_music_obj);
                let impl_addr = if music_obj >= MIN_VALID_ADDR {
                    rd_usize(music_obj + r.off_mo_impl)
                } else {
                    0
                };

                let impl_state = if impl_addr >= MIN_VALID_ADDR {
                    rd_i32(impl_addr + r.off_impl_cur_state)
                } else {
                    -1
                };
                let impl_next = if impl_addr >= MIN_VALID_ADDR {
                    rd_i32(impl_addr + r.off_impl_next_state)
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
                    let delay = rd_u32(impl_addr + r.off_impl_delay_countdown);
                    let is_locked = rd_u8(impl_addr + r.off_impl_is_locked);
                    let anim1 = fn_anim_get((impl_addr + r.off_impl_enter_anim) as *mut c_void);
                    let anim2 = fn_anim_get((impl_addr + r.off_impl_scroll_anim) as *mut c_void);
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
                        rd_i32(impl_addr + r.off_impl_center_entry + r.off_entry_music_id),
                        Ordering::Relaxed,
                    );
                    rt.cur_diff
                        .store(rd_u8(impl_addr + r.off_impl_cur_diff) as i32, Ordering::Relaxed);
                    rt.cur_cat_tab
                        .store(rd_i32(impl_addr + r.off_impl_cur_cat_tab), Ordering::Relaxed);
                    rt.cur_music_idx.store(
                        rd_i32(impl_addr + r.off_impl_cur_music_idx),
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
                        let cur_tab = rd_u32(impl_addr + r.off_impl_cur_cat_tab);
                        if let Some((found_tab, found_idx)) =
                            find_music_across_tabs(r, impl_addr as *mut c_void, target_id, cur_tab)
                        {
                            fn_update_guide(impl_addr as *mut c_void);
                            fn_jump_to(impl_addr as *mut c_void, found_tab, found_tab, found_idx);
                            *((impl_addr + r.off_impl_detail_synced) as *mut u8) = 0;
                            let scroll_anim = (impl_addr + r.off_impl_scroll_anim) as *mut c_void;
                            if fn_anim_get(scroll_anim) == 0 {
                                fn_anim_set(scroll_anim, 7);
                            }

                            let jumped_id =
                                rd_i32(impl_addr + r.off_impl_center_entry + r.off_entry_music_id);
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
    if exe_base < MIN_VALID_ADDR {
        return false;
    }

    let resolved = if let Some(r) = RESOLVED.get() {
        if EXE_BASE.load(Ordering::Acquire) != exe_base {
            return false;
        }
        *r
    } else {
        let Some(view) = PeView::from_mapped_module(exe_base) else {
            return false;
        };
        let Some(r) = resolve_hook(&view) else {
            return false;
        };
        EXE_BASE.store(exe_base, Ordering::Release);
        let _ = RESOLVED.set(r);
        r
    };

    let slot = (exe_base + resolved.ps_vtable_slot_rva) as *mut usize;
    let hook_addr = hook_play_select_update as *const () as usize;
    let current_fn = *slot;
    if current_fn < MIN_VALID_ADDR || current_fn == hook_addr {
        return false;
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
    let Some(r) = RESOLVED.get() else {
        return;
    };
    if orig == 0 || exe_base == 0 {
        return;
    }

    let slot = (exe_base + r.ps_vtable_slot_rva) as *mut usize;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_and_x64_pe() {
        assert!(PeView::from_file_bytes(b"").is_none());
        assert!(PeView::from_file_bytes(b"NOT_A_PE_HEADER").is_none());

        let mut x64_pe = vec![0u8; 0x300];
        x64_pe[0..2].copy_from_slice(&IMAGE_DOS_SIGNATURE.to_le_bytes());
        x64_pe[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        x64_pe[0x80..0x84].copy_from_slice(&IMAGE_NT_SIGNATURE.to_le_bytes());
        x64_pe[0x84..0x86].copy_from_slice(&0x8664u16.to_le_bytes()); // AMD64
        x64_pe[0x86..0x88].copy_from_slice(&1u16.to_le_bytes());
        x64_pe[0x94..0x96].copy_from_slice(&0xf0u16.to_le_bytes());
        x64_pe[0x98..0x9a].copy_from_slice(&0x020bu16.to_le_bytes());
        assert!(PeView::from_file_bytes(&x64_pe).is_none());
    }
}

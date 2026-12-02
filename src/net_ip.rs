use crate::win32::{
    closesocket, connect, getsockname, inet_addr, ntohl, GetProcAddress, LoadLibraryA, WSAIoctl,
    WSASocketA, AF_INET, INVALID_SOCKET, IPPROTO_UDP, SIO_ADDRESS_LIST_QUERY, SOCKADDR_IN,
    SOCK_DGRAM, SOCKET,
};
use core::ffi::c_void;
use std::sync::OnceLock;

type FnGetAdaptersAddresses = unsafe extern "system" fn(
    family: u32,
    flags: u32,
    reserved: *mut c_void,
    addrs: *mut u8,
    size_ptr: *mut u32,
) -> u32;

static GAA_FN: OnceLock<Option<FnGetAdaptersAddresses>> = OnceLock::new();

fn get_adapters_addresses_fn() -> Option<FnGetAdaptersAddresses> {
    *GAA_FN.get_or_init(|| unsafe {
        let iphlp = LoadLibraryA(b"iphlpapi.dll\0".as_ptr());
        if iphlp.is_null() {
            return None;
        }
        let proc = GetProcAddress(iphlp, b"GetAdaptersAddresses\0".as_ptr());
        if proc.is_null() {
            return None;
        }
        Some(core::mem::transmute::<*const c_void, FnGetAdaptersAddresses>(proc))
    })
}

const GAA_FLAG_INCLUDE_GATEWAYS: u32 = 0x0080;
const NO_ERROR: u32 = 0;
const ERROR_BUFFER_OVERFLOW: u32 = 111;
const IF_TYPE_ETHERNET_CSMACD: u32 = 6;
const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;
const IF_TYPE_IEEE80211: u32 = 71;
const IF_OPER_STATUS_UP: i32 = 1;

unsafe fn read_wide_lossy(ptr: *const u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    while len < 512 && *ptr.add(len) != 0 {
        len += 1;
    }
    String::from_utf16_lossy(core::slice::from_raw_parts(ptr, len))
}

fn is_virtual_adapter(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    const VIRT: [&str; 18] = [
        "zerotier",
        "radmin",
        "tailscale",
        "wireguard",
        "wintun",
        "tap-",
        "virtualbox",
        "vmware",
        "hyper-v",
        "vethernet",
        "wsl",
        "npcap",
        "loopback",
        "clash",
        "mihomo",
        "openvpn",
        "hamachi",
        "fake ethernet",
    ];
    VIRT.iter().any(|k| low.contains(k))
}

fn is_ignored_ip(ip: &str) -> bool {
    ip.is_empty() || ip == "0.0.0.0" || ip.starts_with("127.") || ip.starts_with("169.254.")
}

fn format_ipv4_be(ip_host_order: u32) -> String {
    format!(
        "{}.{}.{}.{}",
        (ip_host_order >> 24) & 0xFF,
        (ip_host_order >> 16) & 0xFF,
        (ip_host_order >> 8) & 0xFF,
        ip_host_order & 0xFF
    )
}

fn udp_route_probe(dst_cstr: &[u8]) -> Option<String> {
    unsafe {
        let s = WSASocketA(AF_INET, SOCK_DGRAM, IPPROTO_UDP, core::ptr::null_mut(), 0, 0);
        if s == INVALID_SOCKET {
            return None;
        }
        let mut remote = SOCKADDR_IN::default();
        remote.sin_family = AF_INET as i16;
        remote.sin_port = crate::win32::htons(53);
        remote.sin_addr.s_addr = inet_addr(dst_cstr.as_ptr());

        let mut out = None;
        if connect(s, &remote, core::mem::size_of::<SOCKADDR_IN>() as i32) == 0 {
            let mut local = SOCKADDR_IN::default();
            let mut llen = core::mem::size_of::<SOCKADDR_IN>() as i32;
            if getsockname(s, &mut local, &mut llen) == 0 {
                let ip = format_ipv4_be(ntohl(local.sin_addr.s_addr));
                if !is_ignored_ip(&ip) {
                    out = Some(ip);
                }
            }
        }
        closesocket(s);
        out
    }
}

fn push_cand(cands: &mut Vec<(String, i32)>, ip: String, score: i32) {
    if is_ignored_ip(&ip) {
        return;
    }
    for (existing, sc) in cands.iter_mut() {
        if *existing == ip {
            if score < *sc {
                *sc = score;
            }
            return;
        }
    }
    if cands.len() < 16 {
        cands.push((ip, score));
    }
}

/// Detects the PC's real LAN IPv4 addresses, bypassing segatools `[netenv]` fakes
/// and deprioritizing ZeroTier/Radmin/VPN virtual interfaces.
pub fn detect_lan_ips(override_ip: &str) -> Vec<String> {
    let mut cands: Vec<(String, i32)> = Vec::new();

    if !override_ip.is_empty() {
        push_cand(&mut cands, override_ip.to_owned(), -100);
    }

    // 1. Kernel default-route probe (always returns real PC outbound LAN IP)
    if let Some(ip) = udp_route_probe(b"223.5.5.5\0").or_else(|| udp_route_probe(b"8.8.8.8\0")) {
        push_cand(&mut cands, ip, 0);
    }

    // 2. Dynamic iphlpapi!GetAdaptersAddresses (verified 32-bit offsets with Length guard)
    if let Some(gaa) = get_adapters_addresses_fn() {
        unsafe {
            let mut buflen = 16384u32;
            let mut buf = vec![0u8; buflen as usize];
            let mut ret = gaa(
                AF_INET as u32,
                GAA_FLAG_INCLUDE_GATEWAYS,
                core::ptr::null_mut(),
                buf.as_mut_ptr(),
                &mut buflen,
            );
            if ret == ERROR_BUFFER_OVERFLOW {
                buf.resize(buflen as usize, 0);
                ret = gaa(
                    AF_INET as u32,
                    GAA_FLAG_INCLUDE_GATEWAYS,
                    core::ptr::null_mut(),
                    buf.as_mut_ptr(),
                    &mut buflen,
                );
            }
            if ret == NO_ERROR && buflen > 0 && !buf.is_empty() {
                let mut aa = buf.as_ptr();
                while !aa.is_null() {
                    let struct_len = *(aa as *const u32) as usize;
                    if struct_len < 72 {
                        break;
                    }
                    let next = *(aa.add(8) as *const *const u8);
                    let first_ua = *(aa.add(16) as *const *const u8);
                    let desc_ptr = *(aa.add(36) as *const *const u16);
                    let friendly_ptr = *(aa.add(40) as *const *const u16);
                    let if_type = *(aa.add(64) as *const u32);
                    let oper_status = *(aa.add(68) as *const i32);
                    let first_gw = if struct_len >= 168 {
                        *(aa.add(164) as *const usize)
                    } else {
                        0
                    };

                    if oper_status == IF_OPER_STATUS_UP && if_type != IF_TYPE_SOFTWARE_LOOPBACK {
                        let desc = read_wide_lossy(desc_ptr);
                        let friendly = read_wide_lossy(friendly_ptr);
                        let is_fake = desc.to_ascii_lowercase().contains("fake ethernet");
                        if !is_fake {
                            let is_virt =
                                is_virtual_adapter(&friendly) || is_virtual_adapter(&desc);
                            let has_gw = first_gw != 0;
                            let is_phys = if_type == IF_TYPE_ETHERNET_CSMACD
                                || if_type == IF_TYPE_IEEE80211;
                            let mut ua = first_ua;
                            while !ua.is_null() {
                                let ua_next = *(ua.add(8) as *const *const u8);
                                let sa = *(ua.add(12) as *const *const SOCKADDR_IN);
                                if !sa.is_null() && (*sa).sin_family as i32 == AF_INET {
                                    let ip = format_ipv4_be(ntohl((*sa).sin_addr.s_addr));
                                    let score = if !is_virt && is_phys && has_gw {
                                        5
                                    } else if !is_virt && is_phys {
                                        10
                                    } else if is_virt {
                                        50
                                    } else {
                                        20
                                    };
                                    push_cand(&mut cands, ip, score);
                                }
                                ua = ua_next;
                            }
                        }
                    }
                    aa = next;
                }
            }
        }
    }

    // 3. Fallback: WinSock SIO_ADDRESS_LIST_QUERY
    unsafe {
        let s: SOCKET = WSASocketA(AF_INET, SOCK_DGRAM, IPPROTO_UDP, core::ptr::null_mut(), 0, 0);
        if s != INVALID_SOCKET {
            let mut buf = [0u8; 2048];
            let mut bytes = 0u32;
            if WSAIoctl(
                s,
                SIO_ADDRESS_LIST_QUERY,
                core::ptr::null_mut(),
                0,
                buf.as_mut_ptr() as *mut c_void,
                buf.len() as u32,
                &mut bytes,
                core::ptr::null_mut(),
                core::ptr::null_mut(),
            ) == 0
                && bytes >= 4
            {
                let count = *(buf.as_ptr() as *const i32);
                let arr = buf.as_ptr().add(4);
                for i in 0..count.max(0).min(64) as usize {
                    if 4 + (i + 1) * 8 > bytes as usize {
                        break;
                    }
                    let sa = *(arr.add(i * 8) as *const *const SOCKADDR_IN);
                    if !sa.is_null() && (*sa).sin_family as i32 == AF_INET {
                        let ip = format_ipv4_be(ntohl((*sa).sin_addr.s_addr));
                        let score = if ip.starts_with("192.168.") { 15 } else { 40 };
                        push_cand(&mut cands, ip, score);
                    }
                }
            }
            closesocket(s);
        }
    }

    cands.sort_by_key(|c| c.1);
    let mut ips: Vec<String> = cands.into_iter().take(8).map(|(ip, _)| ip).collect();
    if ips.is_empty() {
        ips.push(String::from("127.0.0.1"));
    }
    ips
}

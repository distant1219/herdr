use crate::platform::host_metrics::{CpuCounters, HostCounters, MemoryUsage, NetworkCounters};
use std::{ffi::CStr, mem::size_of, sync::OnceLock};

pub(crate) fn read_host_counters() -> HostCounters {
    HostCounters {
        cpu: cpu(),
        memory: memory(),
        network: network(),
    }
}

// libc deprecates this binding in favor of a separate Mach crate. Retain one
// host send right for the client lifetime without adding another dependency.
#[allow(deprecated)]
fn host() -> libc::mach_port_t {
    static HOST: OnceLock<libc::mach_port_t> = OnceLock::new();
    *HOST.get_or_init(|| unsafe { libc::mach_host_self() })
}

fn cpu() -> Option<CpuCounters> {
    let mut info: libc::host_cpu_load_info = unsafe { std::mem::zeroed() };
    let mut count = libc::HOST_CPU_LOAD_INFO_COUNT;
    let result = unsafe {
        libc::host_statistics(
            host(),
            libc::HOST_CPU_LOAD_INFO,
            (&mut info as *mut libc::host_cpu_load_info).cast(),
            &mut count,
        )
    };
    if result != libc::KERN_SUCCESS || count < libc::HOST_CPU_LOAD_INFO_COUNT {
        return None;
    }
    Some(CpuCounters {
        total: info.cpu_ticks.iter().map(|v| u64::from(*v)).sum(),
        idle: u64::from(info.cpu_ticks[libc::CPU_STATE_IDLE as usize]),
    })
}

fn memory() -> Option<MemoryUsage> {
    let mut total = 0_u64;
    let mut size = size_of::<u64>();
    if unsafe {
        libc::sysctlbyname(
            c"hw.memsize".as_ptr(),
            (&mut total as *mut u64).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    } != 0
        || size != size_of::<u64>()
    {
        return None;
    }
    let mut info: libc::vm_statistics64 = unsafe { std::mem::zeroed() };
    let mut count = libc::HOST_VM_INFO64_COUNT;
    let required = (std::mem::offset_of!(libc::vm_statistics64, internal_page_count)
        + size_of::<libc::natural_t>())
        / size_of::<libc::integer_t>();
    if unsafe {
        libc::host_statistics64(
            host(),
            libc::HOST_VM_INFO64,
            (&mut info as *mut libc::vm_statistics64).cast(),
            &mut count,
        )
    } != libc::KERN_SUCCESS
        || (count as usize) < required
    {
        return None;
    }
    let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    if page_size <= 0 {
        return None;
    }
    // App memory excludes purgeable pages. Wired and compressed pages remain
    // in use; reclaimable file-backed cache is not counted as app memory.
    let pages = u64::from(
        info.internal_page_count
            .saturating_sub(info.purgeable_count),
    ) + u64::from(info.wire_count)
        + u64::from(info.compressor_page_count);
    Some(MemoryUsage {
        used: pages.saturating_mul(page_size as u64).min(total),
        total,
    })
}

fn network() -> Option<Vec<NetworkCounters>> {
    let mut mib = [libc::CTL_NET, libc::PF_ROUTE, 0, 0, libc::NET_RT_IFLIST2, 0];
    let mut length = 0;
    if unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as u32,
            std::ptr::null_mut(),
            &mut length,
            std::ptr::null_mut(),
            0,
        )
    } != 0
        || length > 4 * 1024 * 1024
    {
        return None;
    }
    let mut bytes = vec![0_u8; length];
    if unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as u32,
            bytes.as_mut_ptr().cast(),
            &mut length,
            std::ptr::null_mut(),
            0,
        )
    } != 0
    {
        return None;
    }
    bytes.truncate(length);
    let mut counters = Vec::new();
    let mut offset = 0;
    while offset < bytes.len() {
        let header = bytes.get(offset..offset + 4)?;
        let length = usize::from(u16::from_ne_bytes([header[0], header[1]]));
        if length < 4 || length > bytes.len() - offset {
            return None;
        }
        if i32::from(header[3]) == libc::RTM_IFINFO2 && length >= size_of::<libc::if_msghdr2>() {
            // Routing messages need not be naturally aligned inside the buffer.
            let info = unsafe {
                bytes
                    .as_ptr()
                    .add(offset)
                    .cast::<libc::if_msghdr2>()
                    .read_unaligned()
            };
            let mut name = [0; libc::IF_NAMESIZE];
            let ptr = unsafe { libc::if_indextoname(u32::from(info.ifm_index), name.as_mut_ptr()) };
            if info.ifm_flags & libc::IFF_UP != 0 && !ptr.is_null() {
                let name = unsafe { CStr::from_ptr(ptr) }.to_str().ok()?;
                // macOS Ethernet/Wi-Fi adapters use en*. Exclude loopback,
                // VPNs, bridges and virtual mirrors to avoid counting twice.
                if name.starts_with("en") {
                    counters.push(NetworkCounters {
                        interface: name.to_owned(),
                        received: info.ifm_data.ifi_ibytes,
                        sent: info.ifm_data.ifi_obytes,
                    });
                }
            }
        }
        offset += length;
    }
    Some(counters)
}

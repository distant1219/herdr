use crate::platform::host_metrics::{CpuCounters, HostCounters, MemoryUsage, NetworkCounters};
use windows_sys::Win32::{
    Foundation::FILETIME,
    NetworkManagement::{
        IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_ROW2},
        Ndis::IfOperStatusUp,
    },
    System::{
        SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
        Threading::GetSystemTimes,
    },
};

pub(crate) fn read_host_counters() -> HostCounters {
    HostCounters {
        cpu: cpu(),
        memory: memory(),
        network: network(),
    }
}

fn cpu() -> Option<CpuCounters> {
    let mut idle = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 {
        return None;
    }
    let ticks = |v: FILETIME| u64::from(v.dwLowDateTime) | (u64::from(v.dwHighDateTime) << 32);
    // Kernel ticks already include idle time.
    Some(CpuCounters {
        total: ticks(kernel).checked_add(ticks(user))?,
        idle: ticks(idle),
    })
}

fn memory() -> Option<MemoryUsage> {
    let mut info = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..MEMORYSTATUSEX::default()
    };
    if unsafe { GlobalMemoryStatusEx(&mut info) } == 0 {
        return None;
    }
    Some(MemoryUsage {
        used: info.ullTotalPhys.saturating_sub(info.ullAvailPhys),
        total: info.ullTotalPhys,
    })
}

fn network() -> Option<Vec<NetworkCounters>> {
    let mut table = std::ptr::null_mut();
    if unsafe { GetIfTable2(&mut table) } != 0 || table.is_null() {
        return None;
    }
    let mut counters = Vec::new();
    // Use Table's field address to account for platform padding before its rows.
    let rows = unsafe {
        std::slice::from_raw_parts(
            std::ptr::addr_of!((*table).Table).cast::<MIB_IF_ROW2>(),
            (*table).NumEntries as usize,
        )
    };
    for row in rows {
        if row.OperStatus != IfOperStatusUp || row.InterfaceAndOperStatusFlags._bitfield & 1 == 0 {
            continue;
        }
        counters.push(NetworkCounters {
            interface: row.InterfaceIndex.to_string(),
            received: row.InOctets,
            sent: row.OutOctets,
        });
    }
    unsafe { FreeMibTable(table.cast()) };
    Some(counters)
}

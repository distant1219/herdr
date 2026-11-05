use crate::platform::host_metrics::{CpuCounters, HostCounters, MemoryUsage, NetworkCounters};

pub(crate) fn read_host_counters() -> HostCounters {
    HostCounters {
        cpu: std::fs::read_to_string("/proc/stat")
            .ok()
            .and_then(|s| cpu(&s)),
        memory: std::fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|s| memory(&s)),
        network: network(),
    }
}

fn cpu(text: &str) -> Option<CpuCounters> {
    let mut fields = text.lines().next()?.split_whitespace();
    if fields.next()? != "cpu" {
        return None;
    }
    // Guest ticks are already included in user/nice; omit their duplicate fields.
    let ticks: Vec<u64> = fields
        .take(8)
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    if ticks.len() < 4 {
        return None;
    }
    Some(CpuCounters {
        total: ticks.iter().try_fold(0_u64, |sum, v| sum.checked_add(*v))?,
        idle: ticks[3].checked_add(ticks.get(4).copied().unwrap_or(0))?,
    })
}

fn memory(text: &str) -> Option<MemoryUsage> {
    let value = |key| {
        text.lines().find_map(|line| {
            line.strip_prefix(key)?
                .split_whitespace()
                .next()?
                .parse::<u64>()
                .ok()?
                .checked_mul(1024)
        })
    };
    let total = value("MemTotal:")?;
    Some(MemoryUsage {
        used: total.saturating_sub(value("MemAvailable:")?),
        total,
    })
}

fn network() -> Option<Vec<NetworkCounters>> {
    let text = std::fs::read_to_string("/proc/net/dev").ok()?;
    let mut result = Vec::new();
    for line in text.lines().skip(2) {
        let (name, fields) = line.split_once(':')?;
        let name = name.trim();
        let sys = std::path::Path::new("/sys/class/net").join(name);
        // Omit virtual adapters which duplicate physical interface traffic.
        if !sys.join("device").exists() {
            continue;
        }
        let flags = std::fs::read_to_string(sys.join("flags")).ok()?;
        let flags = u32::from_str_radix(flags.trim().trim_start_matches("0x"), 16).ok()?;
        if flags & libc::IFF_UP as u32 == 0 {
            continue;
        }
        let fields: Vec<&str> = fields.split_whitespace().collect();
        result.push(NetworkCounters {
            interface: name.to_owned(),
            received: fields.first()?.parse().ok()?,
            sent: fields.get(8)?.parse().ok()?,
        });
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cpu_excludes_guest_and_counts_iowait_as_idle() {
        let v = cpu("cpu 10 20 30 100 20 2 3 4 1000 1000\n").unwrap();
        assert_eq!((v.total, v.idle), (189, 120));
        assert!(cpu("cpu bad 1 2 3").is_none());
        assert!(cpu("cpu 1 2").is_none());
    }
    #[test]
    fn memory_excludes_reclaimable_cache_and_rejects_missing_fields() {
        assert_eq!(
            memory("MemTotal: 1024 kB\nMemAvailable: 256 kB\n"),
            Some(MemoryUsage {
                used: 768 * 1024,
                total: 1024 * 1024
            })
        );
        assert!(memory("MemTotal: 1024 kB\n").is_none());
    }
}

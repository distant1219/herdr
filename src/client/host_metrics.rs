use std::time::{Duration, Instant};

use crate::platform::host_metrics::{HostCounters, MemoryUsage, NetworkCounters};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct HostMetrics {
    pub cpu_percent: Option<u8>,
    pub memory: Option<MemoryUsage>,
    pub download: Option<u64>,
    pub upload: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct HostMetricsLabel {
    pub text: String,
    pub width: u16,
}

impl HostMetrics {
    pub(super) fn label(&self) -> HostMetricsLabel {
        let cpu = self
            .cpu_percent
            .map_or_else(|| "--".into(), |v| format!("{v}%"));
        let memory = self.memory.map_or_else(
            || "--".into(),
            |v| {
                let gib = (1_u64 << 30) as f64;
                format!("{:.1}/{:.1}GiB", v.used as f64 / gib, v.total as f64 / gib)
            },
        );
        let download = self.download.map_or_else(|| "--".into(), format_rate);
        let upload = self.upload.map_or_else(|| "--".into(), format_rate);
        let text = format!("LOCAL CPU {cpu} MEM {memory} ↓{download} ↑{upload}");
        let width =
            unicode_width::UnicodeWidthStr::width(text.as_str()).min(u16::MAX as usize) as u16;
        HostMetricsLabel { text, width }
    }
}

fn format_rate(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B/s", "KiB/s", "MiB/s", "GiB/s", "TiB/s"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit > 0 && value < 10.0 {
        format!("{value:.1}{}", UNITS[unit])
    } else {
        format!("{value:.0}{}", UNITS[unit])
    }
}

#[derive(Default)]
struct Sampler {
    previous: Option<(Instant, HostCounters)>,
}

impl Sampler {
    fn sample(&mut self, now: Instant, current: HostCounters) -> HostMetrics {
        let mut metrics = HostMetrics {
            memory: current.memory.filter(|v| v.total > 0 && v.used <= v.total),
            ..HostMetrics::default()
        };
        if let Some((at, previous)) = self.previous.as_ref().filter(|(at, _)| now > *at) {
            if let Some((before, after)) = previous.cpu.zip(current.cpu) {
                if let Some((total, idle)) = after
                    .total
                    .checked_sub(before.total)
                    .zip(after.idle.checked_sub(before.idle))
                    .filter(|(total, idle)| *total > 0 && idle <= total)
                {
                    metrics.cpu_percent = Some(
                        ((u128::from(total - idle) * 100 + u128::from(total) / 2)
                            / u128::from(total)) as u8,
                    );
                }
            }
            if let Some(elapsed) = now.checked_duration_since(*at).filter(|v| !v.is_zero()) {
                if let Some((before, after)) =
                    previous.network.as_deref().zip(current.network.as_deref())
                {
                    if let Some((received, sent)) = network_delta(before, after) {
                        metrics.download = Some((received as f64 / elapsed.as_secs_f64()) as u64);
                        metrics.upload = Some((sent as f64 / elapsed.as_secs_f64()) as u64);
                    }
                }
            }
        }
        self.previous = Some((now, current));
        metrics
    }
}

fn network_delta(before: &[NetworkCounters], after: &[NetworkCounters]) -> Option<(u64, u64)> {
    let mut total = (0_u64, 0_u64);
    let mut matched = false;
    for current in after {
        let Some(previous) = before.iter().find(|v| v.interface == current.interface) else {
            continue;
        };
        let Some((received, sent)) = current
            .received
            .checked_sub(previous.received)
            .zip(current.sent.checked_sub(previous.sent))
        else {
            continue;
        };
        total.0 = total.0.saturating_add(received);
        total.1 = total.1.saturating_add(sent);
        matched = true;
    }
    (matched || after.is_empty()).then_some(total)
}

/// The watch channel retains only the latest sample when presentation is busy.
pub(super) struct Monitor {
    receiver: tokio::sync::watch::Receiver<Option<HostMetrics>>,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl Monitor {
    pub(super) fn start(enabled: bool) -> Self {
        let (sender, receiver) = tokio::sync::watch::channel(None);
        let task = enabled.then(|| {
            tokio::spawn(async move {
                let mut sampler = Sampler::default();
                let mut interval = tokio::time::interval(Duration::from_secs(1));
                interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                loop {
                    interval.tick().await;
                    let counters = tokio::task::spawn_blocking(crate::platform::read_host_counters)
                        .await
                        .unwrap_or_default();
                    let value = sampler.sample(Instant::now(), counters);
                    if sender.send(Some(value)).is_err() {
                        break;
                    }
                }
            })
        });
        Self { receiver, task }
    }

    pub(super) async fn recv(&mut self) -> HostMetrics {
        loop {
            if self.receiver.changed().await.is_err() {
                return std::future::pending().await;
            }
            if let Some(value) = self.receiver.borrow_and_update().clone() {
                return value;
            }
        }
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::host_metrics::CpuCounters;

    fn counters(total: u64, idle: u64, received: u64, sent: u64) -> HostCounters {
        HostCounters {
            cpu: Some(CpuCounters { total, idle }),
            memory: Some(MemoryUsage {
                used: 12 << 30,
                total: 32 << 30,
            }),
            network: Some(vec![NetworkCounters {
                interface: "physical0".into(),
                received,
                sent,
            }]),
        }
    }

    #[test]
    fn host_metrics_use_counter_deltas_and_actual_elapsed_time() {
        let now = Instant::now();
        let mut sampler = Sampler::default();
        let first = sampler.sample(now, counters(100, 20, 1000, 500));
        assert_eq!(first.cpu_percent, None);
        assert_eq!(first.download, None);
        assert_eq!(first.memory.unwrap().used, 12 << 30);
        let next = sampler.sample(now + Duration::from_secs(2), counters(300, 100, 5096, 2548));
        assert_eq!(next.cpu_percent, Some(60));
        assert_eq!((next.download, next.upload), (Some(2048), Some(1024)));
        assert_eq!(
            next.label().text,
            "LOCAL CPU 60% MEM 12.0/32.0GiB ↓2.0KiB/s ↑1.0KiB/s"
        );
    }

    #[test]
    fn host_metrics_reset_and_new_adapters_never_create_a_spike() {
        let now = Instant::now();
        let mut sampler = Sampler::default();
        sampler.sample(now, counters(100, 20, 10000, 10000));
        let reset = sampler.sample(now + Duration::from_secs(1), counters(10, 2, 10, 10));
        assert_eq!(
            (reset.cpu_percent, reset.download, reset.upload),
            (None, None, None)
        );
        let mut replacement = counters(110, 52, 1_000_000_000, 1_000_000_000);
        replacement.network.as_mut().unwrap()[0].interface = "replacement0".into();
        let next = sampler.sample(now + Duration::from_secs(2), replacement);
        assert_eq!((next.download, next.upload), (None, None));
        let mut stable = counters(210, 52, 1_000_000_100, 1_000_000_200);
        stable.network.as_mut().unwrap()[0].interface = "replacement0".into();
        let next = sampler.sample(now + Duration::from_secs(3), stable);
        assert_eq!(
            (next.cpu_percent, next.download, next.upload),
            (Some(100), Some(100), Some(200))
        );
    }

    #[test]
    fn host_metrics_invalid_samples_clear_stale_values_and_recover() {
        let now = Instant::now();
        let mut sampler = Sampler::default();
        sampler.sample(now, counters(100, 20, 100, 100));
        assert_eq!(
            sampler.sample(now, counters(200, 30, 200, 200)).cpu_percent,
            None
        );
        let invalid = sampler.sample(now + Duration::from_secs(1), counters(200, 300, 300, 300));
        assert_eq!(invalid.cpu_percent, None);
        let missing = sampler.sample(now + Duration::from_secs(2), HostCounters::default());
        assert_eq!(missing, HostMetrics::default());
        let warmup = sampler.sample(now + Duration::from_secs(3), counters(500, 350, 400, 400));
        assert_eq!(warmup.cpu_percent, None);
        assert_eq!(warmup.download, None);
        let next = sampler.sample(now + Duration::from_secs(4), counters(600, 400, 500, 500));
        assert_eq!(next.cpu_percent, Some(50));
        assert_eq!(next.download, Some(100));
    }

    #[test]
    fn host_metrics_unknown_values_and_units_are_explicit() {
        assert_eq!(
            HostMetrics::default().label().text,
            "LOCAL CPU -- MEM -- ↓-- ↑--"
        );
        for (bytes, text) in [
            (0, "0B/s"),
            (1023, "1023B/s"),
            (1024, "1.0KiB/s"),
            (1 << 20, "1.0MiB/s"),
        ] {
            assert_eq!(format_rate(bytes), text);
        }
        let mut sampler = Sampler::default();
        let mut bad_memory = counters(1, 1, 1, 1);
        bad_memory.memory = Some(MemoryUsage { used: 2, total: 1 });
        assert_eq!(sampler.sample(Instant::now(), bad_memory).memory, None);
    }

    #[tokio::test]
    #[ignore = "live native host metrics smoke"]
    async fn native_host_metrics_smoke() {
        let mut monitor = Monitor::start(true);
        for _ in 0..3 {
            let metrics = tokio::time::timeout(Duration::from_secs(5), monitor.recv())
                .await
                .unwrap();
            assert!(metrics.memory.is_some());
            println!("{}", metrics.label().text);
        }
    }
}

use super::*;
use crate::client::host_metrics::HostMetrics;
use crate::platform::host_metrics::MemoryUsage;

fn metrics() -> HostMetrics {
    HostMetrics {
        cpu_percent: Some(23),
        memory: Some(MemoryUsage {
            used: 12 << 30,
            total: 32 << 30,
        }),
        download: Some(1 << 20),
        upload: Some(1024),
    }
}

fn state() -> ClientShellState {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(snapshot()));
    state.set_pane_surface(surface());
    state
}

fn row(frame: &FrameData, y: u16) -> String {
    frame.cells
        [usize::from(y) * usize::from(frame.width)..usize::from(y + 1) * usize::from(frame.width)]
        .iter()
        .map(|cell| cell.symbol.as_str())
        .collect()
}

#[test]
fn host_metrics_reserve_space_and_yield_to_tabs_on_narrow_windows() {
    let mut state = state();
    state.set_host_metrics(metrics());
    let frame = state.compose(150, 20).unwrap();
    let bar = state.layout(150, 20).tab_bar;
    assert!(row(&frame, bar.y).contains("LOCAL CPU 23% MEM 12.0/32.0GiB ↓1.0MiB/s ↑1.0KiB/s"));
    let metrics_x = bar.right() - state.host_metrics.as_ref().unwrap().width;
    assert!(state
        .hits
        .tabs
        .iter()
        .all(|(rect, _)| rect.right() < metrics_x));
    assert!(state.hits.new_tab.right() < metrics_x);
    assert!(state.host_metrics_visible(150, 20));
    let frame = state.compose(70, 20).unwrap();
    assert!(!state.host_metrics_visible(70, 20));
    assert!(!row(&frame, state.layout(70, 20).tab_bar.y).contains("LOCAL CPU"));
    assert!(!state.hits.tabs.is_empty());
}

#[test]
fn host_metrics_do_not_overwrite_server_status_and_survive_endpoint_switches() {
    let mut state = state();
    let mut initial = snapshot();
    initial.tab_bar_right = vec![crate::protocol::ClientShellTabStatusSegment {
        text: "REMOTE".into(),
        accent: false,
    }];
    state.set_snapshot(Box::new(initial));
    assert!(state.set_host_metrics(metrics()));
    assert!(
        !state.set_host_metrics(metrics()),
        "unchanged text needs no redraw"
    );
    let frame = state.compose(160, 20).unwrap();
    let text = row(&frame, state.layout(160, 20).tab_bar.y);
    assert!(text.contains("REMOTE") && text.contains("LOCAL CPU 23%"));
    let before = state.host_metrics.clone();
    use crate::client::endpoint::{
        ClientEndpointId, ClientEndpointStatus, ProfileId, SavedSshEndpoint,
    };
    let profile = SavedSshEndpoint {
        id: ProfileId::parse("0123456789abcdef0123456789abcdef").unwrap(),
        label: "remote".into(),
        target: "host".into(),
        session: "default".into(),
        enabled: true,
    };
    let endpoint = ClientEndpointId::Ssh(profile.id.clone());
    state.set_endpoint_catalog(&[profile]);
    state.set_endpoint_status(&endpoint, ClientEndpointStatus::Online);
    state.set_endpoint_snapshot(&endpoint, Box::new(snapshot()));
    assert!(state.activate_endpoint_projection(&endpoint));
    assert_eq!(state.host_metrics, before);
}

#[test]
#[ignore = "fixed-geometry local metrics composition profile"]
fn host_metrics_render_scale_profile() {
    for count in [1_u16, 15] {
        let mut state = state();
        let mut next = surface();
        next.surface_revision += 1;
        next.frame =
            FrameData::from_ratatui_buffer(&Buffer::with_lines(vec!["x".repeat(120); 30]), None);
        let template = next.panes[0].clone();
        next.panes.clear();
        for index in 0..count {
            let mut pane = template.clone();
            pane.pane_id = format!("pane_{index}");
            pane.inner_rect = SurfaceRect {
                x: if count == 1 { 0 } else { (index % 5) * 24 },
                y: if count == 1 { 0 } else { (index / 5) * 10 },
                width: if count == 1 { 120 } else { 24 },
                height: if count == 1 { 30 } else { 10 },
            };
            pane.rect = pane.inner_rect;
            next.panes.push(pane);
        }
        state.set_pane_surface(next);
        for enabled in [false, true] {
            state.host_metrics = enabled.then(|| metrics().label());
            for _ in 0..20 {
                std::hint::black_box(state.compose(146, 32).unwrap());
            }
            let mut samples = Vec::new();
            for _ in 0..200 {
                let at = std::time::Instant::now();
                std::hint::black_box(state.compose(146, 32).unwrap());
                samples.push(at.elapsed().as_nanos());
            }
            samples.sort_unstable();
            eprintln!(
                "host-metrics panes={count} enabled={enabled} median_ns={} p95_ns={}",
                samples[100], samples[190]
            );
            assert!(state.pending_requests.is_empty());
        }
    }
}

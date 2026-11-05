use super::*;

fn populated(count: usize) -> ClientShellSnapshot {
    let mut snapshot = snapshot();
    for index in 0..count {
        snapshot.agents.push(ClientShellAgent {
            pane_id: format!("pane_{}", index + 1),
            workspace_id: "ws_1".into(),
            tab_id: "tab_1".into(),
            name: Some(format!("Codex-{index}")),
            display_agent: Some("Codex".into()),
            agent: Some("codex".into()),
            title: Some("中文标题与 emoji 🦀 的长文本不会越过侧栏边界".into()),
            terminal_title: None,
            terminal_title_stripped: None,
            agent_status: AgentStatus::Working,
            state_change_seq: 0,
            state_labels: Vec::new(),
            tokens: Vec::new(),
            focused: index == 0,
        });
    }
    snapshot
}

fn state(count: usize) -> ClientShellState {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.config.sidebar_image_icons = false;
    state.set_snapshot(Box::new(populated(count)));
    state.set_pane_surface(surface());
    state
}

#[test]
fn tree_children_use_two_row_hits_and_collapse_without_hiding_workspace() {
    let mut state = state(2);
    let frame = state.compose(106, 20).expect("frame");
    assert_eq!(state.hits.workspaces.len(), 1);
    assert_eq!(state.hits.endpoint_agents.len(), 2);
    let first = state.hits.endpoint_agents[0].0;
    assert_eq!(first.height, 2);
    assert!(first.y > state.hits.workspaces[0].rect.y);
    let second = state.hits.endpoint_agents[1].0;
    assert!(second.y > first.bottom());
    let buffer = frame.to_ratatui_buffer().expect("buffer");
    let stem_x = first.x + 1;
    for y in [first.y - 1, first.y + 1, first.bottom()] {
        assert_eq!(buffer[(stem_x, y)].symbol(), "│");
        assert_ne!(buffer[(stem_x, y)].fg, state.config.palette.sidebar_bg);
    }
    assert_eq!(buffer[(stem_x, first.y)].symbol(), "├");
    assert_eq!(buffer[(stem_x, second.y)].symbol(), "└");
    assert_eq!(buffer[(stem_x, second.y + 1)].symbol(), " ");
    let gap_click = state.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: first.x + 4,
        row: first.bottom(),
        modifiers: KeyModifiers::empty(),
    })]);
    assert!(gap_click.actions.is_empty());
    let toggle = state.hits.workspace_tree_toggles[0].0;
    state.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: toggle.x,
        row: toggle.y,
        modifiers: KeyModifiers::empty(),
    })]);
    state.compose(106, 20).expect("collapsed");
    assert_eq!(state.hits.workspaces.len(), 1);
    assert!(state.hits.endpoint_agents.is_empty());
}

#[test]
fn tree_title_click_focuses_the_stable_pane_id() {
    let mut state = state(2);
    state.compose(106, 20).expect("frame");
    let (rect, _, pane_id) = state.hits.endpoint_agents[1].clone();
    let outcome = state.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: rect.x + 4,
        row: rect.y + 1,
        modifiers: KeyModifiers::empty(),
    })]);
    assert!(outcome.actions.iter().any(|action| matches!(action,
        ClientShellAction::Endpoint { request, .. } if matches!(&request.method,
            crate::api::schema::Method::PaneFocus(target) if target.pane_id == pane_id))));
}

#[test]
fn tree_agent_icons_follow_agent_kind_even_with_custom_names() {
    let mut snapshot = populated(2);
    snapshot.agents[0].name = Some("reviewer".into());
    snapshot.agents[1].name = Some("writer".into());
    snapshot.agents[1].agent = Some("claude".into());
    let mut state = state(0);
    state.set_snapshot(Box::new(snapshot));
    let frame = state.compose(106, 20).expect("frame");
    let buffer = frame.to_ratatui_buffer().expect("buffer");
    let codex = state.hits.endpoint_agents[0].0;
    let claude = state.hits.endpoint_agents[1].0;
    assert_eq!(buffer[(codex.x + 4, codex.y)].symbol(), "›");
    assert_eq!(buffer[(codex.x + 5, codex.y)].symbol(), "_");
    assert_eq!(buffer[(claude.x + 4, claude.y)].symbol(), "✳");
}

#[test]
fn tree_scroll_and_empty_workspace_keep_footer_outside_hit_rows() {
    for count in [0, 1, 15] {
        let mut state = state(count);
        state.compose(106, 12).expect("frame");
        state.workspace_scroll = usize::MAX;
        state.compose(106, 12).expect("scrolled");
        assert!(state.workspace_scroll <= state.hits.workspace_max_scroll);
        assert!(state
            .hits
            .endpoint_agents
            .iter()
            .all(|(rect, _, _)| rect.bottom() <= state.hits.new_workspace.y));
        if count == 15 {
            assert!(state.workspace_scroll > 0);
        }
    }
}

#[test]
fn tree_preserves_explicit_custom_layout_and_priority_mode() {
    let snapshot = populated(1);
    let mut config = ClientShellConfig::from_config(&Config::default());
    assert!(super::super::workspace_tree::enabled(&snapshot, &config));
    config.agent_panel_sort = crate::config::AgentPanelSortConfig::Priority;
    assert!(!super::super::workspace_tree::enabled(&snapshot, &config));
    config.agent_panel_sort = crate::config::AgentPanelSortConfig::Spaces;
    config.agents.rows.clear();
    assert!(!super::super::workspace_tree::enabled(&snapshot, &config));
}

#[test]
fn tree_cjk_title_is_truncated_inside_the_full_selection_background() {
    let mut state = state(1);
    let frame = state.compose(106, 20).expect("frame");
    let rect = state.hits.endpoint_agents[0].0;
    let buffer = frame.to_ratatui_buffer().expect("buffer");
    let title = (rect.x..rect.right())
        .map(|x| buffer[(x, rect.y + 1)].symbol())
        .collect::<String>();
    // Wide glyphs have a continuation cell in the terminal buffer.
    assert!(title.contains('中') && title.contains('文'));
    assert!(title.contains('…'));
    for y in rect.y..rect.bottom() {
        for x in rect.x..rect.right() {
            assert_eq!(buffer[(x, y)].bg, state.config.palette.active_row_bg);
        }
    }
    for height in [1, 2, 3, 4] {
        state.compose(106, height).expect("short window");
    }
}

#[test]
fn tree_keyboard_navigation_expands_a_collapsed_workspace() {
    let mut state = state(2);
    state
        .collapsed_groups
        .insert(super::super::workspace_tree::collapse_key("ws_1"));
    state.compose(106, 20).expect("collapsed");
    assert!(state.hits.endpoint_agents.is_empty());
    state.reveal_endpoint_agent(&ClientEndpointId::Local, "pane_2", 0);
    state.compose(106, 20).expect("expanded");
    assert!(state
        .hits
        .endpoint_agents
        .iter()
        .any(|(_, _, pane)| pane == "pane_2"));
}

#[test]
#[ignore = "manual fixed-geometry client sidebar scaling profile"]
fn tree_render_scale_profile() {
    for count in [1, 15] {
        for (tree, images) in [(false, false), (true, false), (true, true)] {
            let mut state = state(count);
            if !tree {
                state.config.agent_panel_sort = crate::config::AgentPanelSortConfig::Priority;
            }
            state.config.sidebar_image_icons = images;
            let frame = state.compose(106, 40).expect("warmup");
            state.commit_sidebar_icons(frame.sidebar_icon_uploads);
            let start = std::time::Instant::now();
            for _ in 0..1000 {
                std::hint::black_box(state.compose(106, 40).expect("frame"));
            }
            eprintln!(
                "client sidebar tree={tree} images={images} agents={count} frames=1000 elapsed={:?}",
                start.elapsed()
            );
        }
    }
}

#[test]
fn image_icons_follow_visible_tree_and_clear_on_collapse() {
    let mut state = state(2);
    state.config.sidebar_image_icons = true;
    let frame = state.compose(106, 20).expect("frame");
    assert_eq!(state.hits.sidebar_icons.len(), 3);
    let mask = frame.sidebar_icon_uploads;
    assert_ne!(mask, 0);
    // Composition alone must not assume terminal delivery.
    assert_eq!(
        state.compose(106, 20).expect("retry").sidebar_icon_uploads,
        mask
    );
    state.commit_sidebar_icons(mask);
    assert_eq!(
        state.compose(106, 20).expect("cached").sidebar_icon_uploads,
        0
    );
    state.collapsed_groups.insert("workspace-tree:ws_1".into());
    let frame = state.compose(106, 20).expect("collapsed");
    assert_eq!(state.hits.sidebar_icons.len(), 1);
    let output = String::from_utf8(frame.graphics.into_inline_bytes()).unwrap();
    assert!(output.contains("a=d,d=i,i=3000001"));
    assert!(!output.contains("a=p,i=3000001"));
    for width in 1..12 {
        state.compose(width, 8).expect("narrow frame");
        assert!(state
            .hits
            .sidebar_icons
            .iter()
            .all(|(rect, _)| rect.right() <= width));
    }
}

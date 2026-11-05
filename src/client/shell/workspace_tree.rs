//! Client-only workspace/agent tree. Snapshot facts and wire codecs are unchanged.
use super::render::{put_text, ShellRenderState};
use super::*;
use crate::protocol::ClientShellAgent;
use ratatui::{
    text::{Line, Span},
    widgets::{Paragraph, Widget},
};

pub(super) fn enabled(snapshot: &ClientShellSnapshot, config: &ClientShellConfig) -> bool {
    // Explicit token layouts continue to use the configurable flat panels.
    static AGENTS: std::sync::LazyLock<crate::config::AgentsSidebarConfig> =
        std::sync::LazyLock::new(Default::default);
    static SPACES: std::sync::LazyLock<crate::config::SpacesSidebarConfig> =
        std::sync::LazyLock::new(Default::default);
    snapshot.agent_view_label.is_none()
        && config.agent_panel_sort == crate::config::AgentPanelSortConfig::Spaces
        && config.agents == *AGENTS
        && config.spaces == *SPACES
}

pub(super) fn collapse_key(workspace_id: &str) -> String {
    format!("workspace-tree:{workspace_id}")
}

enum Node<'a> {
    Machine(&'a ClientShellEndpoint),
    Workspace(
        &'a ClientEndpointId,
        &'a ClientShellWorkspace,
        bool,
        &'a ClientShellSnapshot,
        WorkspaceEntry,
    ),
    Agent(&'a ClientEndpointId, &'a ClientShellAgent, bool, bool),
}

impl Node<'_> {
    fn height(&self) -> u16 {
        if matches!(self, Self::Agent(..)) {
            2
        } else {
            1
        }
    }
}

fn row_gaps(count: usize) -> Vec<u16> {
    let mut gaps = vec![1; count];
    if let Some(last) = gaps.last_mut() {
        *last = 0;
    }
    gaps
}

fn append_workspace_nodes<'a>(
    nodes: &mut Vec<Node<'a>>,
    snapshot: &'a ClientShellSnapshot,
    endpoint_id: &'a ClientEndpointId,
    collapsed: Option<&HashSet<String>>,
    stale: bool,
) {
    // Index once per snapshot, rather than scanning all panes for each workspace.
    let mut agents = HashMap::<&str, Vec<&ClientShellAgent>>::new();
    for agent in &snapshot.agents {
        agents.entry(&agent.workspace_id).or_default().push(agent);
    }
    let empty = HashSet::new();
    for entry in super::sidebar::workspace_entries(snapshot, collapsed.unwrap_or(&empty)) {
        let workspace = &snapshot.workspaces[entry.index];
        let closed =
            collapsed.is_some_and(|keys| keys.contains(&collapse_key(&workspace.workspace_id)));
        nodes.push(Node::Workspace(
            endpoint_id,
            workspace,
            closed,
            snapshot,
            entry,
        ));
        if !closed {
            if let Some(children) = agents.get(workspace.workspace_id.as_str()) {
                for (index, agent) in children.iter().enumerate() {
                    nodes.push(Node::Agent(
                        endpoint_id,
                        agent,
                        index + 1 == children.len(),
                        stale,
                    ));
                }
            }
        }
    }
}

fn tree_nodes<'a>(
    snapshot: &'a ClientShellSnapshot,
    endpoints: &'a [ClientShellEndpoint],
    active_endpoint_id: &'a ClientEndpointId,
    collapsed_endpoints: &HashSet<ClientEndpointId>,
    collapsed_groups: &HashSet<String>,
    remote_collapsed_groups: &HashMap<ClientEndpointId, HashSet<String>>,
) -> Vec<Node<'a>> {
    let mut nodes = Vec::new();
    if endpoints.len() > 1 {
        for endpoint in endpoints {
            nodes.push(Node::Machine(endpoint));
            if collapsed_endpoints.contains(&endpoint.endpoint_id) {
                continue;
            }
            if let Some(snapshot) = endpoint.snapshot.as_deref() {
                let collapsed = if endpoint.endpoint_id.is_local() {
                    Some(collapsed_groups)
                } else {
                    remote_collapsed_groups.get(&endpoint.endpoint_id)
                };
                append_workspace_nodes(
                    &mut nodes,
                    snapshot,
                    &endpoint.endpoint_id,
                    collapsed,
                    endpoint.status != ClientEndpointStatus::Online,
                );
            }
        }
    } else {
        append_workspace_nodes(
            &mut nodes,
            snapshot,
            active_endpoint_id,
            if active_endpoint_id.is_local() {
                Some(collapsed_groups)
            } else {
                remote_collapsed_groups.get(active_endpoint_id)
            },
            false,
        );
    }
    nodes
}

pub(super) fn render(
    buffer: &mut Buffer,
    area: Rect,
    snapshot: &ClientShellSnapshot,
    config: &ClientShellConfig,
    state: &mut ShellRenderState<'_>,
    hits: &mut ShellHitMap,
) {
    super::render::render_sidebar_background(buffer, area, &config.palette);
    if area.is_empty() {
        return;
    }
    let nodes = tree_nodes(
        snapshot,
        state.endpoints,
        state.active_endpoint_id,
        state.collapsed_endpoints,
        state.collapsed_groups,
        state.remote_collapsed_groups,
    );
    let width = area.width.saturating_sub(1);
    hits.sidebar_divider = Rect::new(area.right() - 1, area.y, 1, area.height);
    put_text(
        buffer,
        area.x,
        area.y,
        width,
        " spaces",
        Style::default()
            .fg(config.palette.overlay0)
            .add_modifier(Modifier::BOLD),
    );
    let body = Rect::new(
        area.x,
        area.y.saturating_add(2),
        width,
        area.height.saturating_sub(3),
    );
    hits.workspace_body = body;
    if width >= 16 {
        let sort = Rect::new(area.x + width - 7, area.y, 7, 1);
        put_text(
            buffer,
            sort.x,
            sort.y,
            sort.width,
            "grouped",
            Style::default().fg(config.palette.overlay0),
        );
        if config.mouse_capture {
            hits.agent_sort_toggle = sort;
        }
    }
    let heights = nodes.iter().map(Node::height).collect::<Vec<_>>();
    let gaps = row_gaps(nodes.len());
    let reveal_navigation = body.height > 0 && std::mem::take(state.reveal_navigation_workspace);
    let reveal_focus = body.height > 0 && std::mem::take(state.reveal_focused_workspace);
    let target = if reveal_navigation {
        nodes.iter().position(|node| matches!(node, Node::Workspace(id, ws, ..) if state.selected_workspace_id.is_some_and(|target| target.matches(id, &ws.workspace_id))))
    } else if reveal_focus {
        nodes.iter().position(|node| matches!(node, Node::Agent(id, agent, ..) if *id == state.active_endpoint_id && agent.focused))
            .or_else(|| nodes.iter().position(|node| matches!(node, Node::Workspace(id, ws, ..) if *id == state.active_endpoint_id && ws.focused)))
    } else {
        None
    };
    if let Some(target) = target {
        *state.workspace_scroll = super::scroll::list_scroll_start_to_reveal(
            &heights,
            &gaps,
            body.height,
            *state.workspace_scroll,
            target,
        );
    }
    let metrics =
        super::scroll::list_scroll_metrics(&heights, &gaps, body.height, *state.workspace_scroll);
    *state.workspace_scroll = metrics
        .max_offset_from_bottom
        .saturating_sub(metrics.offset_from_bottom);
    hits.workspace_max_scroll = metrics.max_offset_from_bottom;
    hits.workspace_scroll_metrics = Some(metrics);
    let scrolling = metrics.max_offset_from_bottom > 0 && width > 1;
    let row_width = width.saturating_sub(u16::from(scrolling));
    let mut y = body.y;
    for (index, node) in nodes.iter().enumerate().skip(*state.workspace_scroll) {
        let height = node.height().min(body.height);
        if height == 0 || y.saturating_add(height) > body.bottom() {
            break;
        }
        let rect = Rect::new(body.x, y, row_width, height);
        match node {
            Node::Machine(endpoint) => {
                let closed = state.collapsed_endpoints.contains(&endpoint.endpoint_id);
                let status_badge = super::endpoint_sidebar::render_endpoint_row(
                    buffer,
                    rect,
                    if closed { "▸" } else { "▾" },
                    endpoint,
                    closed && &endpoint.endpoint_id == state.active_endpoint_id,
                    state.machine_diagnostics,
                    &config.palette,
                );
                hits.machines.push(MachineHit {
                    rect,
                    status_badge,
                    collapse_toggle: Rect::new(
                        rect.x.saturating_add(1),
                        y,
                        u16::from(rect.width > 1),
                        1,
                    ),
                    endpoint_id: endpoint.endpoint_id.clone(),
                });
            }
            Node::Workspace(id, workspace, closed, snapshot, entry) => {
                let selected = state
                    .selected_workspace_id
                    .is_some_and(|target| target.matches(id, &workspace.workspace_id));
                let style = Style::default()
                    .fg(config.palette.text)
                    .add_modifier(Modifier::BOLD);
                let style = if selected {
                    style.bg(super::sidebar::workspace_selection_background(
                        &config.palette,
                    ))
                } else if *id == state.active_endpoint_id
                    && state.dragged_workspace_id == Some(workspace.workspace_id.as_str())
                {
                    style.bg(config.palette.surface1)
                } else if *id == state.active_endpoint_id && workspace.focused {
                    style.bg(super::sidebar::workspace_active_background(
                        &config.palette,
                        state.selected_workspace_id.is_some(),
                    ))
                } else {
                    style
                };
                let empty = HashSet::new();
                let collapsed = if id.is_local() {
                    state.collapsed_groups
                } else {
                    state.remote_collapsed_groups.get(id).unwrap_or(&empty)
                };
                let status =
                    super::sidebar::displayed_workspace_status(snapshot, workspace, collapsed);
                let prefix = if entry.indented {
                    if entry.last_child {
                        "└─ "
                    } else {
                        "├─ "
                    }
                } else {
                    ""
                };
                let available = rect
                    .width
                    .saturating_sub(6 + super::render::display_width(prefix));
                let branch = workspace.branch.as_deref().unwrap_or("");
                let branch = if entry.indented {
                    branch.strip_prefix("worktree/").unwrap_or(branch)
                } else {
                    branch
                };
                let branch = crate::ui::truncate_end(branch, usize::from(available / 2));
                let branch_width = super::render::display_width(&branch);
                let name_width =
                    available.saturating_sub(branch_width + if branch.is_empty() { 0 } else { 2 });
                let name = crate::ui::truncate_end(&workspace.label, usize::from(name_width));
                let padding = name_width.saturating_sub(super::render::display_width(&name));
                let icon_x = rect.x + 2 + super::render::display_width(prefix);
                if config.sidebar_image_icons && icon_x + 2 <= rect.right() {
                    hits.sidebar_icons.push((
                        Rect::new(icon_x, y, 2, 1),
                        super::sidebar_icons::Icon::Folder,
                    ));
                }
                let mut spans = vec![
                    Span::styled(
                        if *closed { "▸ " } else { "▾ " },
                        Style::default().fg(status_color(status, &config.palette)),
                    ),
                    Span::styled(prefix, Style::default().fg(config.palette.overlay0)),
                    Span::styled(
                        if config.sidebar_image_icons {
                            "   "
                        } else if *closed {
                            "📁 "
                        } else {
                            "📂 "
                        },
                        Style::default().fg(config.palette.blue),
                    ),
                    Span::raw(name),
                ];
                if !branch.is_empty() {
                    spans.push(Span::styled(
                        format!("{}  {branch}", " ".repeat(usize::from(padding))),
                        Style::default()
                            .fg(config.palette.overlay0)
                            .remove_modifier(Modifier::BOLD),
                    ));
                }
                Paragraph::new(Line::from(spans))
                    .style(style)
                    .render(rect, buffer);
                let group_toggle = super::sidebar::render_parent_group_toggle(
                    buffer,
                    rect,
                    snapshot,
                    entry.index,
                    collapsed,
                    &config.palette,
                );
                hits.workspace_tree_toggles.push((
                    Rect::new(rect.x, y, rect.width.min(2), 1),
                    (*id).clone(),
                    collapse_key(&workspace.workspace_id),
                ));
                hits.workspaces.push(WorkspaceHit {
                    rect,
                    endpoint_id: (*id).clone(),
                    workspace_id: workspace.workspace_id.clone(),
                    indented: entry.indented,
                    group_toggle,
                });
            }
            Node::Agent(id, agent, last, stale) => {
                if config.sidebar_image_icons && rect.width >= 6 {
                    if let Some(icon) = super::sidebar_icons::agent_icon(agent, config.palette.text)
                    {
                        hits.sidebar_icons
                            .push((Rect::new(rect.x + 4, y, 2, 1), icon));
                    }
                }
                render_agent(
                    buffer,
                    rect,
                    agent,
                    *last,
                    *stale,
                    *id == state.active_endpoint_id,
                    config,
                );
                hits.endpoint_agents
                    .push((rect, (*id).clone(), agent.pane_id.clone()));
            }
        }
        let gap_y = y.saturating_add(height);
        let continues = matches!(node, Node::Agent(_, _, false, _))
            || matches!((node, nodes.get(index + 1)),
                (Node::Workspace(id, workspace, ..), Some(Node::Agent(next_id, agent, ..)))
                    if id == next_id && workspace.workspace_id == agent.workspace_id);
        if continues && gaps[index] > 0 && gap_y < body.bottom() && rect.width > 1 {
            put_text(
                buffer,
                rect.x + 1,
                gap_y,
                1,
                "│",
                Style::default().fg(config.palette.overlay0),
            );
        }
        y = gap_y.saturating_add(gaps[index]);
    }
    if scrolling {
        let track = Rect::new(body.right() - 1, body.y, 1, body.height);
        hits.workspace_scrollbar = track;
        super::scroll::render_list_scrollbar(buffer, track, metrics, &config.palette);
    }
    if let Some(y) = state
        .workspace_drop_indicator_row
        .filter(|y| *y >= body.y && *y < body.bottom())
    {
        put_text(
            buffer,
            body.x,
            y,
            body.width,
            &"─".repeat(usize::from(body.width)),
            Style::default().fg(config.palette.accent),
        );
    }
    let footer = area.bottom() - 1;
    if config.mouse_capture {
        hits.new_workspace = Rect::new(area.x, footer, width.min(5), 1);
        put_text(
            buffer,
            area.x,
            footer,
            width.min(5),
            " new",
            Style::default().fg(config.palette.overlay0),
        );
        if width >= 12 {
            let attention = super::global_menu::global_menu_attention(snapshot);
            let launcher_width = if attention { 8 } else { 6 };
            hits.global_launcher = Rect::new(
                area.x + width - launcher_width - 2,
                footer,
                launcher_width,
                1,
            );
            if attention {
                put_text(
                    buffer,
                    hits.global_launcher.right() - 6,
                    footer,
                    2,
                    "● ",
                    Style::default()
                        .fg(config.palette.accent)
                        .add_modifier(Modifier::BOLD),
                );
            }
            put_text(
                buffer,
                hits.global_launcher.right() - 4,
                footer,
                4,
                "menu",
                Style::default().fg(config.palette.overlay0),
            );
        }
    }
    hits.sidebar_toggle = Rect::new(
        area.right().saturating_sub(2),
        footer,
        u16::from(area.width > 1),
        1,
    );
    put_text(
        buffer,
        hits.sidebar_toggle.x,
        footer,
        hits.sidebar_toggle.width,
        "«",
        Style::default().fg(config.palette.overlay0),
    );
}

impl ClientShellState {
    pub(super) fn reveal_tree_agent(
        &mut self,
        endpoint_id: &ClientEndpointId,
        pane_id: &str,
        previous_body_height: u16,
    ) {
        let workspace_id = self
            .endpoints
            .iter()
            .find(|endpoint| &endpoint.endpoint_id == endpoint_id)
            .and_then(|endpoint| endpoint.snapshot.as_deref())
            .or_else(|| {
                (endpoint_id == &self.active_endpoint_id)
                    .then_some(self.snapshot.as_deref())
                    .flatten()
            })
            .and_then(|snapshot| {
                snapshot
                    .agents
                    .iter()
                    .find(|agent| agent.pane_id == pane_id)
            })
            .map(|agent| agent.workspace_id.clone());
        if let Some(workspace_id) = workspace_id {
            let key = collapse_key(&workspace_id);
            if endpoint_id.is_local() {
                self.collapsed_groups.remove(&key);
            } else if let Some(groups) = self.remote_collapsed_groups.get_mut(endpoint_id) {
                groups.remove(&key);
            }
        }
        self.collapsed_endpoints.remove(endpoint_id);
        let Some(snapshot) = self.snapshot.as_deref() else {
            return;
        };
        let nodes = tree_nodes(
            snapshot,
            &self.endpoints,
            &self.active_endpoint_id,
            &self.collapsed_endpoints,
            &self.collapsed_groups,
            &self.remote_collapsed_groups,
        );
        let Some(target) = nodes.iter().position(|node| matches!(node, Node::Agent(id, agent, ..) if *id == endpoint_id && agent.pane_id == pane_id)) else { return; };
        let heights = nodes.iter().map(Node::height).collect::<Vec<_>>();
        self.workspace_scroll = super::scroll::list_scroll_start_to_reveal(
            &heights,
            &row_gaps(nodes.len()),
            self.hits.workspace_body.height.max(previous_body_height),
            self.workspace_scroll,
            target,
        );
        self.reveal_focused_workspace = false;
    }
}

fn render_agent(
    buffer: &mut Buffer,
    rect: Rect,
    agent: &ClientShellAgent,
    last: bool,
    stale: bool,
    active: bool,
    config: &ClientShellConfig,
) {
    let palette = &config.palette;
    let base = if active && agent.focused {
        Style::default().bg(palette.active_row_bg)
    } else {
        Style::default()
    };
    let base = if stale {
        base.add_modifier(Modifier::DIM)
    } else {
        base
    };
    let name = agent
        .name
        .as_deref()
        .or(agent.display_agent.as_deref())
        .or(agent.agent.as_deref())
        .unwrap_or("agent");
    let status = agent
        .state_labels
        .iter()
        .find(|(key, _)| key == status_text(agent.agent_status))
        .map(|(_, label)| label.as_str())
        .unwrap_or_else(|| status_text(agent.agent_status));
    let color = if stale {
        palette.overlay0
    } else {
        status_color(agent.agent_status, palette)
    };
    let kind = agent
        .agent
        .as_deref()
        .or(agent.display_agent.as_deref())
        .unwrap_or("");
    let (icon, icon_color) =
        if kind.eq_ignore_ascii_case("claude") || kind.eq_ignore_ascii_case("claude-code") {
            ("✳  ", palette.peach)
        } else if kind.eq_ignore_ascii_case("codex") {
            ("›_ ", palette.teal)
        } else {
            ("◇  ", palette.overlay1)
        };
    let icon = if config.sidebar_image_icons
        && super::sidebar_icons::agent_icon(agent, palette.text).is_some()
    {
        "   "
    } else {
        icon
    };
    let available = rect.width.saturating_sub(8);
    let status_label = format!(
        "{} {status}",
        status_icon(agent.agent_status, config.status_indicators)
    );
    let status_label =
        crate::ui::truncate_end(&status_label, usize::from(available.saturating_sub(7)));
    let status_width = super::render::display_width(&status_label);
    let name_width = available.saturating_sub(status_width + 2);
    let name = crate::ui::truncate_end(name, usize::from(name_width));
    let padding = name_width.saturating_sub(super::render::display_width(&name)) + 2;
    let line = Line::from(vec![
        Span::styled(
            if last { " └─ " } else { " ├─ " },
            Style::default().fg(palette.overlay0),
        ),
        Span::styled(
            icon,
            Style::default().fg(if stale { palette.overlay0 } else { icon_color }),
        ),
        Span::styled(
            name,
            Style::default()
                .fg(palette.text)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("{}{status_label}", " ".repeat(usize::from(padding))),
            Style::default().fg(color),
        ),
    ]);
    Paragraph::new(line)
        .style(base)
        .render(Rect::new(rect.x, rect.y, rect.width, 1), buffer);
    if rect.height > 1 {
        let title = agent
            .title
            .as_deref()
            .or(agent.terminal_title_stripped.as_deref())
            .or(agent.terminal_title.as_deref())
            .unwrap_or("");
        Paragraph::new(Line::from(vec![
            Span::styled(
                if last { "       " } else { " │     " },
                Style::default().fg(palette.overlay0),
            ),
            Span::styled(
                crate::ui::truncate_end(title, usize::from(rect.width.saturating_sub(8))),
                Style::default().fg(palette.subtext0),
            ),
        ]))
        .style(base)
        .render(Rect::new(rect.x, rect.y + 1, rect.width, 1), buffer);
    }
}

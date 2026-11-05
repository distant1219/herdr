//! Client-owned brand images. IDs are outside pane image namespaces (10k–910k
//! and the native/direct high-bit ranges). Placement deletion retains PNG data.
use super::*;
use crate::kitty_graphics::{GraphicsOperation, GraphicsOutput};
use crate::protocol::ClientShellAgent;
use ratatui::style::Color;
use std::sync::{Arc, LazyLock};

#[derive(Clone, Copy, Debug)]
pub(super) enum Icon {
    Claude,
    CodexDark,
    CodexLight,
    Folder,
}

static ASSETS: LazyLock<[Arc<[u8]>; 4]> = LazyLock::new(|| {
    [
        Arc::from(include_bytes!("../../../assets/sidebar/claude.png").as_slice()),
        Arc::from(include_bytes!("../../../assets/sidebar/codex-dark.png").as_slice()),
        Arc::from(include_bytes!("../../../assets/sidebar/codex-light.png").as_slice()),
        Arc::from(include_bytes!("../../../assets/sidebar/folder.png").as_slice()),
    ]
});

pub(super) fn agent_icon(agent: &ClientShellAgent, color: Color) -> Option<Icon> {
    let kind = agent
        .agent
        .as_deref()
        .or(agent.display_agent.as_deref())
        .unwrap_or("");
    if kind.eq_ignore_ascii_case("claude") || kind.eq_ignore_ascii_case("claude-code") {
        Some(Icon::Claude)
    } else if kind.eq_ignore_ascii_case("codex") {
        let light_text = match color {
            Color::Rgb(r, g, b) => u32::from(r) + u32::from(g) + u32::from(b) > 384,
            Color::Black | Color::DarkGray => false,
            _ => true,
        };
        Some(if light_text {
            Icon::CodexDark
        } else {
            Icon::CodexLight
        })
    } else {
        None
    }
}

pub(super) fn encode(
    placements: &[(Rect, Icon)],
    delivered: u8,
    occlusion: &crate::kitty_graphics::surface::Occlusion,
) -> (GraphicsOutput, u8) {
    let mut output = GraphicsOutput::default();
    for index in 0..4 {
        if delivered & (1 << index) != 0 {
            output.push_bytes(
                format!("\x1b_Ga=d,d=i,i={},q=2;\x1b\\", 3_000_000 + index).into_bytes(),
            );
        }
    }
    let mut uploaded = 0;
    for (placement, (rect, icon)) in placements.iter().enumerate() {
        if occlusion.intersects(*rect) {
            continue;
        }
        let index = *icon as usize;
        let bit = 1 << index;
        let id = 3_000_000 + index;
        if (delivered | uploaded) & bit == 0 {
            output.operations.push(GraphicsOperation::Upload {
                control: format!("a=t,t=d,f=100,i={id},q=2"),
                data: Arc::clone(&ASSETS[index]),
            });
            uploaded |= bit;
        }
        output.push_bytes(
            format!(
                "\x1b[{};{}H\x1b_Ga=p,i={id},p={},c=2,r=1,C=1,q=2;\x1b\\",
                rect.y + 1,
                rect.x + 1,
                placement + 1
            )
            .into_bytes(),
        );
    }
    (output, uploaded)
}

impl ClientShellState {
    pub(crate) fn commit_sidebar_icons(&mut self, uploaded: u8) {
        self.sidebar_icons_delivered |= uploaded;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uploads_are_deduplicated_and_retry_until_delivery() {
        let placements = [
            (Rect::new(2, 2, 2, 1), Icon::Claude),
            (Rect::new(2, 4, 2, 1), Icon::Claude),
        ];
        let occlusion = crate::kitty_graphics::surface::Occlusion::default();
        for _ in 0..2 {
            let (output, mask) = encode(&placements, 0, &occlusion);
            assert_eq!(mask, 1);
            assert_eq!(
                output
                    .operations
                    .iter()
                    .filter(|op| matches!(op, GraphicsOperation::Upload { .. }))
                    .count(),
                1
            );
        }
        let (output, mask) = encode(&placements, 1, &occlusion);
        assert_eq!(mask, 0);
        assert!(output
            .operations
            .iter()
            .all(|op| matches!(op, GraphicsOperation::Bytes(_))));
        let (output, _) = encode(&[], 1, &occlusion);
        assert!(String::from_utf8(output.into_inline_bytes())
            .unwrap()
            .contains("a=d,d=i,i=3000000"));
    }

    #[test]
    fn overlays_hide_intersecting_icons() {
        let mut occlusion = crate::kitty_graphics::surface::Occlusion::default();
        occlusion.cover(Rect::new(3, 2, 10, 1));
        let (output, mask) = encode(&[(Rect::new(2, 2, 2, 1), Icon::Claude)], 0, &occlusion);
        assert!(output.is_empty());
        assert_eq!(mask, 0);
    }
}

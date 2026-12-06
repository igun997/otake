//! The AI panel of a media file: its transcript, summary, minutes and
//! speakers. Not ported yet; this is the seam it will sit in. It gets the
//! workspace, the file and the player, and follows the player's position.

use gpui_kit::prelude::*;
use gpui_kit::{div, Context, Entity, FontWeight, Subscription, Window};

use crate::media::format::format_clock;
use crate::media::player::{Load, Player};
use crate::theme::{self, ActivePalette as _};
use crate::workspace::Workspace;

pub struct AiPanel {
    #[allow(dead_code)]
    workspace: Entity<Workspace>,
    #[allow(dead_code)]
    path: String,
    player: Option<Entity<Player>>,
    _following: Option<Subscription>,
}

impl AiPanel {
    /// The panel of the file at `path`, next to its `player` when it has one.
    pub fn new(
        workspace: Entity<Workspace>,
        path: String,
        player: Option<Entity<Player>>,
        cx: &mut Context<Self>,
    ) -> AiPanel {
        let following = player
            .as_ref()
            .map(|player| cx.observe(player, |_, _, cx| cx.notify()));
        AiPanel {
            workspace,
            path,
            player,
            _following: following,
        }
    }
}

impl Render for AiPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette().clone();
        let clock = self.player.as_ref().and_then(|player| {
            let player = player.read(cx);
            match player.load() {
                Load::Ready => Some(format!(
                    "{} of {}",
                    format_clock(player.position()),
                    format_clock(player.duration().unwrap_or(0.0)),
                )),
                _ => None,
            }
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p(theme::PAGE_PAD_NARROW)
            .text_size(theme::TEXT_UI)
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.text)
                    .child("AI"),
            )
            .child(
                div()
                    .text_color(palette.text_muted)
                    .child("The AI panel is not in this build yet."),
            )
            .when_some(clock, |panel, clock| {
                panel.child(
                    div()
                        .text_size(theme::TEXT_SMALL)
                        .text_color(palette.text_faint)
                        .child(clock),
                )
            })
    }
}

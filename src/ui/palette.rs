use gpui::{div, prelude::*, px, rgb, Rgba, SharedString};

use crate::app_state::ConnectionState;

#[derive(Clone, Copy)]
pub(super) struct Palette {
    pub(super) app_bg: Rgba,
    pub(super) toolbar: Rgba,
    pub(super) panel: Rgba,
    pub(super) surface: Rgba,
    pub(super) surface_active: Rgba,
    pub(super) editor: Rgba,
    pub(super) bubble_in: Rgba,
    pub(super) bubble_out: Rgba,
    pub(super) border: Rgba,
    pub(super) border_variant: Rgba,
    pub(super) text: Rgba,
    pub(super) text_muted: Rgba,
    pub(super) accent: Rgba,
    pub(super) success: Rgba,
    pub(super) warning: Rgba,
    pub(super) danger: Rgba,
}

impl Default for Palette {
    fn default() -> Self {
        // Colors derived from WhatsApp's official brand palette:
        //   #25D366  Mountain Meadow  — brand green (accent / success)
        //   #E6FFDA  Snow Flurry      — light sent-bubble tint
        //   #FCF5EB  Linen            — warm off-white
        //   #111B21  Bunker           — deep navy-black (base background)
        //   #FFFFFF  White
        Self {
            // Background hierarchy built on top of Bunker (#111B21)
            app_bg: rgb(0x0b1014),         // darker than Bunker
            toolbar: rgb(0x111b21),        // Bunker — exact brand color
            panel: rgb(0x111b21),          // Bunker
            surface: rgb(0x182229),        // slightly lighter than Bunker
            surface_active: rgb(0x1f2c34), // hover / selected surface
            editor: rgb(0x090d10),         // deepest background

            // Chat bubbles
            bubble_in: rgb(0x182229),  // incoming — Bunker-derived dark teal
            bubble_out: rgb(0x005c4b), // outgoing — deep WhatsApp green (Snow Flurry dark analogue)

            // Borders derived from Bunker
            border: rgb(0x2a3942),
            border_variant: rgb(0x3b4a54),

            // Text
            text: rgb(0xe9edef),       // near-white, WhatsApp chat text
            text_muted: rgb(0x8696a0), // muted label text

            // Brand green from Mountain Meadow (#25D366)
            accent: rgb(0x25d366),
            success: rgb(0x25d366),

            // Status colors (unchanged semantics, adjusted to complement brand palette)
            warning: rgb(0xe2b86f),
            danger: rgb(0xf15c6d),
        }
    }
}

pub(super) fn status_details(state: &ConnectionState, palette: Palette) -> (SharedString, Rgba) {
    match state {
        ConnectionState::Starting => ("Starting".into(), palette.warning),
        ConnectionState::WaitingForQr => ("Pairing".into(), palette.warning),
        ConnectionState::Connected => ("Connected".into(), palette.success),
        ConnectionState::LoggedOut(_) => ("Logged out".into(), palette.danger),
        ConnectionState::Error(_) => ("Error".into(), palette.danger),
        ConnectionState::Stopped => ("Stopped".into(), palette.text_muted),
    }
}

pub(super) fn status_chip(label: SharedString, color: Rgba, palette: Palette) -> impl IntoElement {
    div()
        .h(px(24.0))
        .px(px(9.0))
        .flex()
        .items_center()
        .rounded(px(4.0))
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .text_color(color)
        .text_xs()
        .child(label)
}

pub(super) fn panel_header(
    title: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    palette: Palette,
) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .h(px(34.0))
        .px(px(10.0))
        .border_b_1()
        .border_color(palette.border)
        .bg(palette.panel)
        .child(div().text_color(palette.text).text_xs().child(title.into()))
        .child(
            div()
                .text_color(palette.text_muted)
                .text_xs()
                .child(detail.into()),
        )
}

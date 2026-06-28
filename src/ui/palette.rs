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
        Self {
            app_bg: rgb(0x101214),
            toolbar: rgb(0x171a1d),
            panel: rgb(0x141719),
            surface: rgb(0x1c2124),
            surface_active: rgb(0x242a2e),
            editor: rgb(0x0f1113),
            bubble_in: rgb(0x20282b),
            bubble_out: rgb(0x1f3a2f),
            border: rgb(0x2b3236),
            border_variant: rgb(0x374146),
            text: rgb(0xd8dde0),
            text_muted: rgb(0x8c969b),
            accent: rgb(0x68c18f),
            success: rgb(0x68c18f),
            warning: rgb(0xe2b86f),
            danger: rgb(0xf18c8e),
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

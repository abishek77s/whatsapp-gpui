use gpui::{div, prelude::*, px, Context, ElementId, MouseButton, SharedString};

use crate::{
    app_state::{InputTarget, WhatsAppViewer},
    model::ComposeMode,
};

use super::palette::Palette;

pub(super) fn composer(
    app: &WhatsAppViewer,
    palette: Palette,
    cx: &mut Context<WhatsAppViewer>,
) -> impl IntoElement {
    let mode_label: Option<SharedString> = match &app.chat.compose_mode {
        ComposeMode::New => None,
        ComposeMode::Reply(quoted) => Some(format!("Replying to {}", preview(&quoted.text)).into()),
        ComposeMode::Edit { message_id } => {
            let label = app
                .chat
                .message_in_selected_chat(message_id)
                .map(|message| format!("Editing {}", preview(&message.text)))
                .unwrap_or_else(|| format!("Editing {message_id}"));
            Some(label.into())
        }
    };
    let send_label = if matches!(app.chat.compose_mode, ComposeMode::Edit { .. }) {
        "Save"
    } else {
        "Send"
    };

    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .p(px(10.0))
        .border_t_1()
        .border_color(palette.border)
        .bg(palette.toolbar)
        .when_some(mode_label, |this, label| {
            this.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_xs()
                            .text_color(palette.text_muted)
                            .flex_grow()
                            .truncate()
                            .child(label),
                    )
                    .child(
                        div()
                            .id("cancel-compose-btn")
                            .h(px(22.0))
                            .px(px(8.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.0))
                            .border_1()
                            .border_color(palette.border)
                            .bg(palette.surface)
                            .text_color(palette.text)
                            .text_xs()
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.chat.clear_composition();
                                    cx.notify();
                                }),
                            )
                            .child("Cancel"),
                    ),
            )
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(composer_field(app, palette, cx))
                .child(
                    div()
                        .id("send-btn")
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .justify_center()
                        .h(px(34.0))
                        .px(px(14.0))
                        .bg(if app.chat.selected_chat.is_some() {
                            palette.accent
                        } else {
                            palette.surface_active
                        })
                        .rounded(px(4.0))
                        .text_color(if app.chat.selected_chat.is_some() {
                            palette.app_bg
                        } else {
                            palette.text_muted
                        })
                        .text_sm()
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                this.send_composer();
                                this.focus_handle.focus(window);
                                cx.notify();
                            }),
                        )
                        .child(send_label),
                ),
        )
}

fn preview(text: &str) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = collapsed.chars();
    let preview: String = chars.by_ref().take(80).collect();
    if chars.next().is_some() {
        format!("\"{preview}...\"")
    } else {
        format!("\"{preview}\"")
    }
}

pub(super) fn composer_field(
    app: &WhatsAppViewer,
    palette: Palette,
    cx: &mut Context<WhatsAppViewer>,
) -> impl IntoElement {
    editable_field(
        "composer-input",
        &app.chat.composer_text,
        app.chat.cursor_pos,
        app.chat.selected_range.clone(),
        palette,
        cx,
    )
}

fn editable_field(
    id: impl Into<ElementId>,
    text: &str,
    cursor_pos: usize,
    selected_range: Option<std::ops::Range<usize>>,
    palette: Palette,
    cx: &mut Context<WhatsAppViewer>,
) -> impl IntoElement {
    let cursor_pos = cursor_pos.min(text.len());
    let selection_range =
        selected_range.filter(|range| range.start < range.end && range.end <= text.len());
    let has_selection = selection_range.is_some();
    let (before_cursor, selected_text, after_cursor): (
        SharedString,
        Option<SharedString>,
        SharedString,
    ) = if let Some(range) = selection_range {
        (
            text[..range.start].to_string().into(),
            Some(text[range.clone()].to_string().into()),
            text[range.end..].to_string().into(),
        )
    } else {
        (
            text[..cursor_pos].to_string().into(),
            None,
            text[cursor_pos..].to_string().into(),
        )
    };

    div()
        .id(id)
        .flex()
        .items_center()
        .h(px(34.0))
        .min_w(px(0.0))
        .flex_grow()
        .px(px(10.0))
        .bg(palette.editor)
        .rounded(px(4.0))
        .border_1()
        .border_color(palette.border)
        .text_color(palette.text)
        .text_sm()
        .font_family(".ZedMono")
        .overflow_x_hidden()
        .cursor_text()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                this.chat.focus_input(InputTarget::Composer);
                this.focus_handle.focus(window);
                cx.notify();
            }),
        )
        .when(text.is_empty(), |this| {
            this.child(div().text_color(palette.text_muted).child("Message"))
        })
        .child(before_cursor)
        .when_some(selected_text, |this, selected| {
            this.child(
                div()
                    .bg(palette.accent)
                    .text_color(palette.app_bg)
                    .child(selected),
            )
        })
        .when(!has_selection, |this| {
            this.child(
                div()
                    .w(px(1.5))
                    .h(px(16.0))
                    .bg(palette.accent)
                    .flex_shrink_0(),
            )
        })
        .child(after_cursor)
}

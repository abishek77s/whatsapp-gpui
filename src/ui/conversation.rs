use gpui::{div, prelude::*, px, AnyElement, ClipboardItem, Context, MouseButton, SharedString};

use crate::{app_state::WhatsAppViewer, model::MessageStatus};

use super::palette::Palette;

pub(super) fn conversation_header(
    app: &WhatsAppViewer,
    detail: SharedString,
    palette: Palette,
) -> impl IntoElement {
    let selected_chat = app.chat.selected_chat_summary();
    let title: SharedString = selected_chat
        .map(|chat| chat.title.clone())
        .unwrap_or_else(|| "Select a chat".to_string())
        .into();
    let subtitle: SharedString = selected_chat
        .map(|chat| {
            if chat.is_group {
                chat.participant_count
                    .map(|count| format!("Group - {count} members"))
                    .unwrap_or_else(|| "Group".to_string())
            } else {
                "Direct chat".to_string()
            }
        })
        .unwrap_or_default()
        .into();

    div()
        .flex()
        .items_center()
        .justify_between()
        .h(px(48.0))
        .px(px(12.0))
        .border_b_1()
        .border_color(palette.border)
        .bg(palette.toolbar)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .min_w(px(0.0))
                .child(
                    div()
                        .text_sm()
                        .text_color(palette.text)
                        .truncate()
                        .child(title),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(palette.text_muted)
                        .truncate()
                        .child(subtitle),
                ),
        )
        .child(div().text_xs().text_color(palette.text_muted).child(detail))
}

pub(super) fn message_actions(
    app: &WhatsAppViewer,
    palette: Palette,
    cx: &mut Context<WhatsAppViewer>,
) -> AnyElement {
    let Some(selected) = app.chat.selected_message() else {
        return div().id("message-actions-empty").into_any_element();
    };

    let can_edit = selected.from_me && selected.status != MessageStatus::Deleted;
    let selected_label: SharedString = format!("Selected {}", preview(&selected.text)).into();
    let selected_text = selected.text.clone();

    div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .h(px(38.0))
        .px(px(12.0))
        .border_b_1()
        .border_color(palette.border)
        .bg(palette.panel)
        .child(
            div()
                .text_xs()
                .text_color(palette.text_muted)
                .flex_grow()
                .truncate()
                .child(selected_label),
        )
        .child(
            div()
                .id("reply-btn")
                .h(px(24.0))
                .px(px(9.0))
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
                    cx.listener(|this, _, window, cx| {
                        if this.chat.start_reply() {
                            this.focus_handle.focus(window);
                            cx.notify();
                        }
                    }),
                )
                .child("Reply"),
        )
        .child(
            div()
                .id("copy-btn")
                .h(px(24.0))
                .px(px(9.0))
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
                    cx.listener(move |this, _, window, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(selected_text.clone()));
                        this.command_status = Some("Copied message".to_string());
                        this.focus_handle.focus(window);
                        cx.notify();
                    }),
                )
                .child("Copy"),
        )
        .child(
            div()
                .id("edit-btn")
                .h(px(24.0))
                .px(px(9.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.0))
                .border_1()
                .border_color(palette.border)
                .bg(if can_edit {
                    palette.surface
                } else {
                    palette.panel
                })
                .text_color(if can_edit {
                    palette.text
                } else {
                    palette.text_muted
                })
                .text_xs()
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        if this.chat.start_edit() {
                            this.focus_handle.focus(window);
                            cx.notify();
                        }
                    }),
                )
                .child("Edit"),
        )
        .child(
            div()
                .id("delete-btn")
                .h(px(24.0))
                .px(px(9.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.0))
                .border_1()
                .border_color(palette.border)
                .bg(if can_edit {
                    palette.surface
                } else {
                    palette.panel
                })
                .text_color(if can_edit {
                    palette.danger
                } else {
                    palette.text_muted
                })
                .text_xs()
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.delete_selected_message();
                        cx.notify();
                    }),
                )
                .child("Delete"),
        )
        .into_any_element()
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

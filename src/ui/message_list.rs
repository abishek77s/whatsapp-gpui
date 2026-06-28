use gpui::{div, list, prelude::*, px, AnyElement, Context, MouseButton, SharedString};

use crate::{
    app_state::WhatsAppViewer,
    model::{MessageStatus, TextMessage},
};

use super::{
    palette::Palette,
    render_debug::{clamp_render_range, log_render_range, range_stats, render_timer},
    scrollbar::message_list_scrollbar,
};

const MESSAGE_LIST_RENDER_TARGET: &str = "whatsapp_text_viewer::ui::message_list";

pub(super) fn message_list(
    app: &WhatsAppViewer,
    palette: Palette,
    cx: &mut Context<WhatsAppViewer>,
) -> AnyElement {
    if app.chat.selected_chat.is_none() {
        div()
            .id("message-list-empty")
            .flex()
            .flex_grow()
            .items_center()
            .justify_center()
            .text_color(palette.text_muted)
            .text_sm()
            .child("Select a chat")
            .into_any_element()
    } else if app.chat.selected_message_count() == 0 {
        div()
            .id("message-list-empty-chat")
            .flex()
            .flex_grow()
            .items_center()
            .justify_center()
            .text_color(palette.text_muted)
            .text_sm()
            .child("No text messages")
            .into_any_element()
    } else {
        div()
            .id("message-list")
            .relative()
            .flex_grow()
            .min_h(px(0.0))
            .overflow_hidden()
            .child(
                list(
                    app.message_list_state.clone(),
                    cx.processor(move |this, index: usize, _window, cx| {
                        let requested = index..index.saturating_add(1);
                        let total_count = this.chat.selected_message_count();
                        let range = clamp_render_range(requested.clone(), total_count);
                        let started_at = render_timer(MESSAGE_LIST_RENDER_TARGET);
                        let Some(message) = this.chat.selected_message_at(index) else {
                            let stats = range_stats(requested, range, total_count);
                            log_render_range(
                                MESSAGE_LIST_RENDER_TARGET,
                                "message_list",
                                stats,
                                started_at,
                            );
                            return div().into_any_element();
                        };

                        let row = message_row(
                            index,
                            message,
                            this.chat.selected_message.as_deref() == Some(message.id.as_str()),
                            palette,
                            cx,
                        )
                        .into_any_element();
                        let stats = range_stats(requested, range, total_count);
                        log_render_range(
                            MESSAGE_LIST_RENDER_TARGET,
                            "message_list",
                            stats,
                            started_at,
                        );
                        row
                    }),
                )
                .size_full()
                .p(px(12.0)),
            )
            .child(message_list_scrollbar(app, palette, cx))
            .child(latest_messages_button(app, palette, cx))
            .into_any_element()
    }
}

fn latest_messages_button(
    app: &WhatsAppViewer,
    palette: Palette,
    cx: &mut Context<WhatsAppViewer>,
) -> AnyElement {
    let message_count = app.chat.selected_message_count();
    let scroll_top = app.message_list_state.logical_scroll_top();
    let is_at_latest = message_count == 0 || scroll_top.item_ix >= message_count;
    if is_at_latest {
        return div().id("latest-messages-btn").into_any_element();
    }

    div()
        .id("latest-messages-btn")
        .absolute()
        .right(px(22.0))
        .bottom(px(16.0))
        .h(px(32.0))
        .px(px(12.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.0))
        .border_1()
        .border_color(palette.border_variant)
        .bg(palette.surface)
        .text_color(palette.text)
        .text_sm()
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                this.scroll_to_latest_messages();
                this.focus_handle.focus(window);
                cx.notify();
            }),
        )
        .child("Latest")
        .into_any_element()
}

fn message_row(
    index: usize,
    message: &TextMessage,
    selected: bool,
    palette: Palette,
    cx: &mut Context<WhatsAppViewer>,
) -> impl IntoElement {
    let message_id = message.id.clone();
    let sender: SharedString = message.sender_display_name.clone().into();
    let text: SharedString = message.text.clone().into();
    let status = message_status_text(&message.status);

    div()
        .id(("message", index))
        .flex()
        .w_full()
        .pb(px(8.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .w_full()
                .p(px(10.0))
                .rounded(px(4.0))
                .border_1()
                .border_color(if selected {
                    palette.accent
                } else {
                    palette.border
                })
                .bg(if message.from_me {
                    palette.bubble_out
                } else {
                    palette.bubble_in
                })
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        this.chat.select_message(message_id.clone());
                        this.focus_handle.focus(window);
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .text_xs()
                        .child(
                            div()
                                .text_color(if message.from_me {
                                    palette.warning
                                } else {
                                    palette.accent
                                })
                                .truncate()
                                .child(sender),
                        )
                        .child(
                            div()
                                .ml_auto()
                                .text_color(palette.text_muted)
                                .truncate()
                                .child(status),
                        ),
                )
                .child(
                    div()
                        .text_color(if message.status == MessageStatus::Deleted {
                            palette.text_muted
                        } else {
                            palette.text
                        })
                        .text_sm()
                        .line_height(px(20.0))
                        .child(text),
                ),
        )
}

fn message_status_text(status: &MessageStatus) -> SharedString {
    match status {
        MessageStatus::Received => SharedString::new_static("received"),
        MessageStatus::Sent => SharedString::new_static("sent"),
        MessageStatus::Sending => SharedString::new_static("sending"),
        MessageStatus::Failed(message) => format!("failed: {message}").into(),
        MessageStatus::Edited => SharedString::new_static("edited"),
        MessageStatus::Deleted => SharedString::new_static("deleted"),
    }
}

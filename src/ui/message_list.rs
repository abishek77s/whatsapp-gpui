use std::sync::Arc;

use gpui::{
    div, img, list, prelude::*, px, AnyElement, Context, Image, ImageFormat, MouseButton,
    ObjectFit, SharedString,
};

use crate::{
    app_state::WhatsAppViewer,
    model::{MessageKind, MessageMedia, MessageMediaFormat, MessageStatus, TextMessage},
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
                            this.chat.profile_picture_media(&message.sender).cloned(),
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
    avatar_media: Option<MessageMedia>,
    palette: Palette,
    cx: &mut Context<WhatsAppViewer>,
) -> impl IntoElement {
    let message_id = message.id.clone();
    let sender: SharedString = message.sender_display_name.clone().into();
    let text: SharedString = message.text.clone().into();
    let status = message_status_text(&message.status);
    let from_me = message.from_me;
    let avatar_label: SharedString = avatar_label(&message.sender_display_name).into();
    let is_emoji_only = is_emoji_only(&message.text);
    let reaction_text: SharedString = message.reactions.join(" ").into();
    let has_reactions = !message.reactions.is_empty();

    div()
        .id(("message", index))
        .flex()
        .justify_end()
        .when(!from_me, |this| this.justify_start())
        .w_full()
        .pb(px(7.0))
        .px(px(4.0))
        .child(
            div()
                .flex()
                .items_end()
                .gap(px(7.0))
                .max_w(px(520.0))
                .when(from_me, |this| this.justify_end())
                .when(!from_me, |this| {
                    this.child(avatar(avatar_label.clone(), avatar_media.clone(), palette))
                })
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_end()
                        .when(!from_me, |this| this.items_start())
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(5.0))
                                .min_w(px(86.0))
                                .max_w(px(460.0))
                                .px(px(11.0))
                                .py(px(8.0))
                                .rounded(px(8.0))
                                .border_1()
                                .border_color(if selected {
                                    palette.accent
                                } else if matches!(message.kind, MessageKind::Sticker) {
                                    palette.border_variant
                                } else {
                                    palette.border
                                })
                                .bg(if from_me {
                                    palette.bubble_out
                                } else if matches!(message.kind, MessageKind::Sticker) {
                                    palette.surface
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
                                                .text_color(if from_me {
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
                                .child(message_body(message, text, is_emoji_only, palette))
                                .when(has_reactions, |this| {
                                    this.child(
                                        div()
                                            .px(px(7.0))
                                            .py(px(2.0))
                                            .rounded(px(8.0))
                                            .bg(palette.panel)
                                            .text_color(palette.text)
                                            .text_sm()
                                            .child(reaction_text),
                                    )
                                }),
                        ),
                )
                .when(from_me, |this| {
                    this.child(avatar(avatar_label, avatar_media, palette))
                }),
        )
}

fn avatar(label: SharedString, media: Option<MessageMedia>, palette: Palette) -> AnyElement {
    let fallback_label = label.clone();
    div()
        .flex_none()
        .w(px(30.0))
        .h(px(30.0))
        .mb(px(2.0))
        .rounded(px(15.0))
        .overflow_hidden()
        .child(media.map_or_else(
            || avatar_initials(label, palette).into_any_element(),
            |media| {
                img(Arc::new(Image::from_bytes(
                    image_format(media.format),
                    media.bytes,
                )))
                .w(px(30.0))
                .h(px(30.0))
                .object_fit(ObjectFit::Cover)
                .with_fallback(move || {
                    avatar_initials(fallback_label.clone(), palette).into_any_element()
                })
                .into_any_element()
            },
        ))
        .into_any_element()
}

fn avatar_initials(label: SharedString, palette: Palette) -> impl IntoElement {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(palette.surface_active)
        .border_1()
        .border_color(palette.border_variant)
        .text_color(palette.text)
        .text_xs()
        .child(label)
}

fn message_body(
    message: &TextMessage,
    text: SharedString,
    is_emoji_only: bool,
    palette: Palette,
) -> impl IntoElement {
    let media = matches!(
        message.kind,
        MessageKind::Image | MessageKind::Video | MessageKind::Sticker
    );

    div()
        .text_color(if message.status == MessageStatus::Deleted {
            palette.text_muted
        } else {
            palette.text
        })
        .line_height(px(20.0))
        .when_else(
            is_emoji_only,
            |this| this.text_2xl().line_height(px(30.0)),
            |this| this.text_sm(),
        )
        .when(media, |this| {
            this.px(px(9.0))
                .py(px(7.0))
                .rounded(px(6.0))
                .bg(palette.panel)
                .text_color(palette.text_muted)
        })
        .when_else(
            matches!(message.kind, MessageKind::Sticker),
            |this| {
                this.child(
                    sticker_media(message.media.as_ref(), palette)
                        .unwrap_or_else(|| div().child(text.clone()).into_any_element()),
                )
            },
            |this| this.child(text.clone()),
        )
}

fn sticker_media(media: Option<&MessageMedia>, palette: Palette) -> Option<AnyElement> {
    let media = media?;
    Some(
        div()
            .w(px(132.0))
            .h(px(132.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.0))
            .bg(palette.panel)
            .overflow_hidden()
            .child(
                img(Arc::new(Image::from_bytes(
                    image_format(media.format),
                    media.bytes.clone(),
                )))
                .w(px(128.0))
                .h(px(128.0))
                .object_fit(ObjectFit::Contain)
                .with_fallback(move || {
                    div()
                        .text_color(palette.text_muted)
                        .text_sm()
                        .child("sticker received")
                        .into_any_element()
                }),
            )
            .into_any_element(),
    )
}

fn image_format(format: MessageMediaFormat) -> ImageFormat {
    match format {
        MessageMediaFormat::Png => ImageFormat::Png,
        MessageMediaFormat::Jpeg => ImageFormat::Jpeg,
        MessageMediaFormat::Webp => ImageFormat::Webp,
        MessageMediaFormat::Gif => ImageFormat::Gif,
    }
}

fn avatar_label(name: &str) -> String {
    let mut initials = name
        .split_whitespace()
        .filter_map(|part| part.chars().next())
        .take(2)
        .collect::<String>();
    if initials.is_empty() {
        initials = "?".to_string();
    }
    initials.to_uppercase()
}

fn is_emoji_only(text: &str) -> bool {
    let mut meaningful = 0;
    for ch in text.chars().filter(|ch| !ch.is_whitespace()) {
        meaningful += 1;
        if meaningful > 6 || ch.is_ascii_alphanumeric() || ch.is_ascii_punctuation() {
            return false;
        }
    }
    meaningful > 0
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

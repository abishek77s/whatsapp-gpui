use std::sync::Arc;

use gpui::{
    div, img, prelude::*, px, uniform_list, AnyElement, Context, Image, ImageFormat, MouseButton,
    ObjectFit, SharedString,
};

use crate::{
    app_state::WhatsAppViewer,
    model::{ChatSummary, MessageMedia, MessageMediaFormat},
};

use super::{
    palette::Palette,
    render_debug::{clamp_render_range, log_render_range, range_stats, render_timer},
    scrollbar::chat_list_scrollbar,
};

const CHAT_LIST_RENDER_TARGET: &str = "whatsapp_text_viewer::ui::chat_list";

pub(super) fn chat_list(
    app: &WhatsAppViewer,
    palette: Palette,
    cx: &mut Context<WhatsAppViewer>,
) -> AnyElement {
    let chat_count = app.chat.chats.len();
    if chat_count == 0 {
        div()
            .id("chat-list-empty")
            .flex()
            .flex_grow()
            .items_center()
            .justify_center()
            .text_color(palette.text_muted)
            .text_sm()
            .child("No chats yet")
            .into_any_element()
    } else {
        div()
            .id("chat-list")
            .relative()
            .flex_grow()
            .min_h(px(0.0))
            .overflow_hidden()
            .child(
                uniform_list(
                    "chat-list-items",
                    chat_count,
                    cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                        let requested = range.clone();
                        let total_count = this.chat.chats.len();
                        let range = clamp_render_range(range, total_count);
                        let started_at = render_timer(CHAT_LIST_RENDER_TARGET);
                        let rows = range
                            .clone()
                            .filter_map(|index| {
                                let chat = this.chat.chats.get(index)?;
                                Some(chat_row(
                                    index,
                                    chat,
                                    this.chat.selected_chat.as_deref() == Some(chat.jid.as_str()),
                                    this.chat.profile_picture_media(&chat.jid).cloned(),
                                    palette,
                                    cx,
                                ))
                            })
                            .collect::<Vec<_>>();
                        let stats = range_stats(requested, range, total_count);
                        log_render_range(CHAT_LIST_RENDER_TARGET, "chat_list", stats, started_at);
                        rows
                    }),
                )
                .size_full()
                .track_scroll(app.chat_list_scroll_handle.clone()),
            )
            .child(chat_list_scrollbar(app, palette, cx))
            .into_any_element()
    }
}

fn chat_row(
    index: usize,
    chat: &ChatSummary,
    selected: bool,
    avatar_media: Option<MessageMedia>,
    palette: Palette,
    cx: &mut Context<WhatsAppViewer>,
) -> impl IntoElement {
    let jid = chat.jid.clone();
    let title: SharedString = chat.title.clone().into();
    let preview: SharedString = chat
        .last_message
        .clone()
        .unwrap_or_else(|| chat.jid.clone())
        .into();
    let meta: SharedString = if chat.is_group {
        chat.participant_count
            .map(|count| format!("{count} members"))
            .unwrap_or_else(|| "Group".to_string())
            .into()
    } else {
        "Direct".into()
    };
    let unread = chat.unread_count;
    let avatar_label: SharedString = avatar_label(&chat.title).into();

    div()
        .id(("chat", index))
        .flex()
        .items_center()
        .gap(px(9.0))
        .w_full()
        .min_w(px(0.0))
        .h(px(58.0))
        .px(px(10.0))
        .py(px(9.0))
        .overflow_hidden()
        .border_b_1()
        .border_color(palette.border)
        .bg(if selected {
            palette.surface_active
        } else {
            palette.panel
        })
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, window, cx| {
                this.select_chat(jid.clone());
                this.focus_handle.focus(window);
                cx.notify();
            }),
        )
        .child(chat_avatar(avatar_label, avatar_media, palette))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .min_w(px(0.0))
                .flex_grow()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .min_w(px(0.0))
                                .flex_grow()
                                .text_color(palette.text)
                                .text_sm()
                                .truncate()
                                .child(title),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .max_w(px(82.0))
                                .text_color(palette.text_muted)
                                .text_xs()
                                .truncate()
                                .child(meta),
                        )
                        .when(unread > 0, |this| {
                            this.child(
                                div()
                                    .flex_shrink_0()
                                    .max_w(px(44.0))
                                    .h(px(18.0))
                                    .px(px(6.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(4.0))
                                    .bg(palette.accent)
                                    .text_color(palette.app_bg)
                                    .text_xs()
                                    .child(format!("{unread}")),
                            )
                        }),
                )
                .child(
                    div()
                        .text_color(palette.text_muted)
                        .text_xs()
                        .line_height(px(16.0))
                        .truncate()
                        .child(preview),
                ),
        )
}

fn chat_avatar(label: SharedString, media: Option<MessageMedia>, palette: Palette) -> AnyElement {
    let fallback_label = label.clone();
    div()
        .flex_none()
        .w(px(36.0))
        .h(px(36.0))
        .rounded(px(18.0))
        .overflow_hidden()
        .child(media.map_or_else(
            || avatar_initials(label, palette).into_any_element(),
            |media| {
                img(Arc::new(Image::from_bytes(
                    image_format(media.format),
                    media.bytes,
                )))
                .w(px(36.0))
                .h(px(36.0))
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

fn image_format(format: MessageMediaFormat) -> ImageFormat {
    match format {
        MessageMediaFormat::Png => ImageFormat::Png,
        MessageMediaFormat::Jpeg => ImageFormat::Jpeg,
        MessageMediaFormat::Webp => ImageFormat::Webp,
        MessageMediaFormat::Gif => ImageFormat::Gif,
    }
}

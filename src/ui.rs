mod chat_list;
mod composer;
mod conversation;
mod keyboard;
mod message_list;
mod pairing;
mod palette;
mod render_debug;
mod scrollbar;

use gpui::{div, prelude::*, px, Context, Render, SharedString, Window};

use crate::app_state::WhatsAppViewer;

use self::{
    chat_list::chat_list,
    composer::composer,
    conversation::{conversation_header, message_actions},
    message_list::message_list,
    pairing::pairing_strip,
    palette::{panel_header, status_chip, status_details, Palette},
};

impl Render for WhatsAppViewer {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_scroll_lists();

        let palette = Palette::default();
        let (status_label, status_color) = status_details(&self.state, palette);
        let chat_count: SharedString = format!("{} chats", self.chat.chats.len()).into();
        let message_count: SharedString = self
            .chat
            .selected_chat
            .as_ref()
            .map(|_| format!("{} messages", self.chat.selected_message_count()))
            .unwrap_or_else(|| "No chat selected".to_string())
            .into();

        div()
            .id("root")
            .flex()
            .flex_col()
            .size_full()
            .bg(palette.app_bg)
            .text_color(palette.text)
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(40.0))
                    .px(px(12.0))
                    .bg(palette.toolbar)
                    .border_b_1()
                    .border_color(palette.border_variant)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(div().size(px(8.0)).rounded(px(4.0)).bg(palette.accent))
                            .child(div().text_sm().child("WhatsApp Text")),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .when_some(self.command_status.clone(), |this, status| {
                                this.child(
                                    div()
                                        .text_color(palette.text_muted)
                                        .text_xs()
                                        .truncate()
                                        .child(status),
                                )
                            })
                            .child(status_chip(status_label, status_color, palette)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_grow()
                    .min_h(px(0.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_none()
                            .w(px(330.0))
                            .min_w(px(280.0))
                            .h_full()
                            .overflow_hidden()
                            .bg(palette.panel)
                            .border_r_1()
                            .border_color(palette.border)
                            .child(pairing_strip(self, palette))
                            .child(panel_header("CHATS", chat_count, palette))
                            .child(chat_list(self, palette, cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_grow()
                            .min_w(px(0.0))
                            .h_full()
                            .bg(palette.editor)
                            .child(conversation_header(self, message_count, palette))
                            .child(message_actions(self, palette, cx))
                            .child(message_list(self, palette, cx))
                            .child(composer(self, palette, cx)),
                    ),
            )
    }
}

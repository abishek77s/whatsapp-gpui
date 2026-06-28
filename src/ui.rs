use gpui::{
    canvas, div, fill, list, point, prelude::*, px, rgb, size, uniform_list, AnyElement, Bounds,
    Context, ElementId, KeyDownEvent, MouseButton, Rgba, SharedString, Window,
};

use crate::{
    app_state::{ConnectionState, InputTarget, WhatsAppViewer},
    model::{ChatSummary, ComposeMode, MessageStatus, TextMessage},
    qr::QrMatrix,
};

enum QrRender {
    Matrix(QrMatrix),
    Error(String),
}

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
                            .w(px(330.0))
                            .min_w(px(280.0))
                            .h_full()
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

#[derive(Clone, Copy)]
struct Palette {
    app_bg: Rgba,
    toolbar: Rgba,
    panel: Rgba,
    surface: Rgba,
    surface_active: Rgba,
    editor: Rgba,
    bubble_in: Rgba,
    bubble_out: Rgba,
    border: Rgba,
    border_variant: Rgba,
    text: Rgba,
    text_muted: Rgba,
    accent: Rgba,
    success: Rgba,
    warning: Rgba,
    danger: Rgba,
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

fn status_details(state: &ConnectionState, palette: Palette) -> (SharedString, Rgba) {
    match state {
        ConnectionState::Starting => ("Starting".into(), palette.warning),
        ConnectionState::WaitingForQr => ("Pairing".into(), palette.warning),
        ConnectionState::Connected => ("Connected".into(), palette.success),
        ConnectionState::LoggedOut(_) => ("Logged out".into(), palette.danger),
        ConnectionState::Error(_) => ("Error".into(), palette.danger),
        ConnectionState::Stopped => ("Stopped".into(), palette.text_muted),
    }
}

fn status_chip(label: SharedString, color: Rgba, palette: Palette) -> impl IntoElement {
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

fn panel_header(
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

fn pairing_strip(app: &WhatsAppViewer, palette: Palette) -> impl IntoElement {
    let state_text: SharedString = match &app.state {
        ConnectionState::Starting => "Opening session".into(),
        ConnectionState::WaitingForQr => app
            .qr_timeout_secs
            .map(|secs| format!("Scan QR within {secs}s"))
            .unwrap_or_else(|| "Scan QR".to_string())
            .into(),
        ConnectionState::Connected => "Linked session active".into(),
        ConnectionState::LoggedOut(reason) => format!("Logged out: {reason}").into(),
        ConnectionState::Error(message) => message.clone().into(),
        ConnectionState::Stopped => "Runtime stopped".into(),
    };

    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .p(px(10.0))
        .border_b_1()
        .border_color(palette.border)
        .child(
            div()
                .text_sm()
                .text_color(palette.text)
                .line_height(px(18.0))
                .child(state_text),
        )
        .when_some(
            app.qr_matrix
                .clone()
                .map(QrRender::Matrix)
                .or_else(|| app.qr_render_error.clone().map(QrRender::Error)),
            |this, qr| this.child(qr_render(qr, palette)),
        )
}

fn qr_render(qr: QrRender, palette: Palette) -> impl IntoElement {
    let base = div()
        .id("qr-render")
        .flex()
        .items_center()
        .justify_center()
        .w_full()
        .h(px(248.0))
        .flex_none()
        .p(px(10.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(palette.border)
        .bg(palette.editor);

    match qr {
        QrRender::Matrix(matrix) => base.child(qr_matrix(matrix)),
        QrRender::Error(error) => base
            .text_color(palette.danger)
            .text_xs()
            .font_family(".ZedMono")
            .line_height(px(16.0))
            .child(error),
    }
}

fn qr_matrix(matrix: QrMatrix) -> impl IntoElement {
    div()
        .id("qr-matrix")
        .size(px(224.0))
        .bg(rgb(0xffffff))
        .child(
            canvas(
                move |_, _, _| matrix,
                |canvas_bounds, matrix, window, _| {
                    window.paint_quad(fill(canvas_bounds, rgb(0xffffff)));

                    if matrix.width == 0 {
                        return;
                    }

                    let bounds_width = f32::from(canvas_bounds.size.width);
                    let bounds_height = f32::from(canvas_bounds.size.height);
                    let origin_left = f32::from(canvas_bounds.origin.x);
                    let origin_top = f32::from(canvas_bounds.origin.y);
                    let available_side = bounds_width.min(bounds_height);
                    let module_side = (available_side / matrix.width as f32).max(1.0);
                    let qr_side = module_side * matrix.width as f32;
                    let origin_x = origin_left + (bounds_width - qr_side) / 2.0;
                    let origin_y = origin_top + (bounds_height - qr_side) / 2.0;

                    for y in 0..matrix.width {
                        for x in 0..matrix.width {
                            if !matrix.modules[y * matrix.width + x] {
                                continue;
                            }

                            let cell_bounds = Bounds::new(
                                point(
                                    px(origin_x + x as f32 * module_side),
                                    px(origin_y + y as f32 * module_side),
                                ),
                                size(px(module_side), px(module_side)),
                            );
                            window.paint_quad(fill(cell_bounds, rgb(0x000000)));
                        }
                    }
                },
            )
            .size_full(),
        )
}

fn chat_list(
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
        uniform_list(
            "chat-list",
            chat_count,
            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                range
                    .filter_map(|index| {
                        let chat = this.chat.chats.get(index)?;
                        Some(chat_row(
                            index,
                            chat,
                            this.chat.selected_chat.as_deref() == Some(chat.jid.as_str()),
                            palette,
                            cx,
                        ))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .flex_grow()
        .min_h(px(0.0))
        .into_any_element()
    }
}

fn chat_row(
    index: usize,
    chat: &ChatSummary,
    selected: bool,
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

    div()
        .id(("chat", index))
        .flex()
        .flex_col()
        .gap(px(4.0))
        .h(px(58.0))
        .px(px(10.0))
        .py(px(9.0))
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
                this.chat.select_chat(jid.clone());
                this.focus_handle.focus(window);
                cx.notify();
            }),
        )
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
                        .text_color(palette.text_muted)
                        .text_xs()
                        .truncate()
                        .child(meta),
                )
                .when(unread > 0, |this| {
                    this.child(
                        div()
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
        )
}

fn conversation_header(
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

fn message_actions(
    app: &WhatsAppViewer,
    palette: Palette,
    cx: &mut Context<WhatsAppViewer>,
) -> impl IntoElement {
    let selected = app.chat.selected_message();
    let can_edit =
        selected.is_some_and(|message| message.from_me && message.status != MessageStatus::Deleted);
    let selected_label = selected
        .map(|message| format!("Selected {}", message.id))
        .unwrap_or_else(|| "No message selected".to_string());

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
}

fn message_list(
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
            .flex_grow()
            .min_h(px(0.0))
            .child(
                list(
                    app.message_list_state.clone(),
                    cx.processor(move |this, index: usize, _window, cx| {
                        let Some(message) = this.chat.selected_message_at(index) else {
                            return div().into_any_element();
                        };

                        message_row(
                            index,
                            message,
                            this.chat.selected_message.as_deref() == Some(message.id.as_str()),
                            palette,
                            cx,
                        )
                        .into_any_element()
                    }),
                )
                .size_full()
                .p(px(12.0)),
            )
            .into_any_element()
    }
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

fn composer(
    app: &WhatsAppViewer,
    palette: Palette,
    cx: &mut Context<WhatsAppViewer>,
) -> impl IntoElement {
    let mode_label: Option<SharedString> = match &app.chat.compose_mode {
        ComposeMode::New => None,
        ComposeMode::Reply(quoted) => {
            Some(format!("Replying to {}", quoted.sender_display_name).into())
        }
        ComposeMode::Edit { message_id } => Some(format!("Editing {message_id}").into()),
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

fn composer_field(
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

impl WhatsAppViewer {
    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keystroke = &event.keystroke;
        let key = keystroke.key.as_str();
        let modifiers = &keystroke.modifiers;

        if modifiers.secondary() && !modifiers.alt && !modifiers.function {
            match key {
                "a" | "A" => {
                    self.chat.select_all();
                    cx.notify();
                    return;
                }
                "v" | "V" => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                        let text = text.replace('\n', " ").replace('\r', " ");
                        self.chat.insert_str(&text);
                        cx.notify();
                    }
                    return;
                }
                _ => {}
            }
        }

        match key {
            "enter" => {
                self.send_composer();
                cx.notify();
            }
            "escape" => {
                self.chat.clear_composition();
                self.chat.selected_message = None;
                cx.notify();
            }
            "backspace" => {
                self.chat.backspace();
                cx.notify();
            }
            "delete" => {
                self.chat.delete();
                cx.notify();
            }
            "left" => {
                self.chat.move_left();
                cx.notify();
            }
            "right" => {
                self.chat.move_right();
                cx.notify();
            }
            "home" => {
                self.chat.move_home();
                cx.notify();
            }
            "end" => {
                self.chat.move_end();
                cx.notify();
            }
            _ => {
                if let Some(key_char) = &keystroke.key_char {
                    for c in key_char.chars() {
                        self.chat.insert_char(c);
                    }
                    cx.notify();
                } else if key.len() == 1 {
                    let c = key.chars().next().unwrap();
                    if c.is_ascii_graphic() || c == ' ' {
                        self.chat.insert_char(c);
                        cx.notify();
                    }
                }
            }
        }
    }
}

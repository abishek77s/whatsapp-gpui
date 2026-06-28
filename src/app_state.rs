use std::{
    collections::HashSet,
    ops::Range,
    sync::mpsc::{self, Receiver, TryRecvError},
    time::Duration,
};

use gpui::{App, Context, FocusHandle, Focusable, Timer};

use crate::{
    model::{
        chat_title_from_jid, is_group_jid, ChatSummary, ComposeMode, GroupChatMetadata,
        IncomingChat, MessageStatus, QuotedMessage, TextMessage,
    },
    qr,
    qr::QrMatrix,
    runtime::{self, AppEvent, RuntimeCommand, RuntimeCommandSender, RuntimeConfig},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectionState {
    Starting,
    WaitingForQr,
    Connected,
    LoggedOut(String),
    Error(String),
    Stopped,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InputTarget {
    Composer,
}

#[derive(Debug, Default)]
pub struct ChatStore {
    pub chats: Vec<ChatSummary>,
    pub messages: Vec<TextMessage>,
    pub selected_chat: Option<String>,
    pub selected_message: Option<String>,
    pub composer_text: String,
    pub compose_mode: ComposeMode,
    pub active_input: InputTarget,
    pub cursor_pos: usize,
    pub selected_range: Option<Range<usize>>,
    seen_messages: HashSet<String>,
}

impl Default for InputTarget {
    fn default() -> Self {
        Self::Composer
    }
}

impl ChatStore {
    pub fn import_history_chat(&mut self, chat: IncomingChat) -> usize {
        let title = chat
            .title
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| chat_title_from_jid(&chat.jid));
        self.ensure_chat(&chat.jid, Some(title), chat.is_group);

        let mut imported = 0;
        for message in chat.messages {
            if self.merge_text_message_with_unread(message, false) {
                imported += 1;
            }
        }

        if let Some(summary) = self
            .chats
            .iter_mut()
            .find(|summary| summary.jid == chat.jid)
        {
            summary.unread_count = chat.unread_count;
        }
        self.sort_chats();
        imported
    }

    pub fn merge_text_message(&mut self, message: TextMessage) -> bool {
        self.merge_text_message_with_unread(message, true)
    }

    pub fn apply_group_metadata(&mut self, groups: Vec<GroupChatMetadata>) {
        for group in groups {
            self.ensure_chat(&group.jid, Some(group.title), true);
            if let Some(summary) = self
                .chats
                .iter_mut()
                .find(|summary| summary.jid == group.jid)
            {
                summary.participant_count = Some(group.participant_count);
            }
        }
        self.sort_chats();
    }

    pub fn apply_edit(&mut self, chat_jid: &str, message_id: &str, text: String) -> bool {
        let Some(message) = self
            .messages
            .iter_mut()
            .find(|message| message.chat_jid == chat_jid && message.id == message_id)
        else {
            return false;
        };

        message.text = text;
        message.status = MessageStatus::Edited;
        self.refresh_chat_summary(chat_jid);
        true
    }

    pub fn apply_delete(&mut self, chat_jid: &str, message_id: &str) -> bool {
        let Some(message) = self
            .messages
            .iter_mut()
            .find(|message| message.chat_jid == chat_jid && message.id == message_id)
        else {
            return false;
        };

        message.text = "This message was deleted".to_string();
        message.status = MessageStatus::Deleted;
        self.refresh_chat_summary(chat_jid);
        true
    }

    pub fn select_chat(&mut self, jid: String) {
        if self.selected_chat.as_deref() != Some(jid.as_str()) {
            self.selected_message = None;
            self.clear_composition();
        }
        self.selected_chat = Some(jid.clone());
        if let Some(chat) = self.chats.iter_mut().find(|chat| chat.jid == jid) {
            chat.unread_count = 0;
        }
    }

    pub fn select_message(&mut self, message_id: String) {
        if self.selected_message.as_deref() == Some(message_id.as_str()) {
            self.selected_message = None;
        } else {
            self.selected_message = Some(message_id);
        }
    }

    pub fn selected_chat_summary(&self) -> Option<&ChatSummary> {
        let jid = self.selected_chat.as_deref()?;
        self.chats.iter().find(|chat| chat.jid == jid)
    }

    pub fn selected_message(&self) -> Option<&TextMessage> {
        let chat_jid = self.selected_chat.as_deref()?;
        let message_id = self.selected_message.as_deref()?;
        self.messages
            .iter()
            .find(|message| message.chat_jid == chat_jid && message.id == message_id)
    }

    pub fn messages_for_selected_chat(&self) -> Vec<&TextMessage> {
        let Some(chat_jid) = self.selected_chat.as_deref() else {
            return Vec::new();
        };

        self.messages
            .iter()
            .filter(|message| message.chat_jid == chat_jid)
            .collect()
    }

    pub fn start_reply(&mut self) -> bool {
        let Some(message) = self.selected_message().cloned() else {
            return false;
        };

        self.compose_mode = ComposeMode::Reply(QuotedMessage {
            id: message.id,
            sender: message.sender,
            sender_display_name: message.sender_display_name,
            text: message.text,
        });
        self.composer_text.clear();
        self.cursor_pos = 0;
        self.selected_range = None;
        true
    }

    pub fn start_edit(&mut self) -> bool {
        let Some(message) = self.selected_message().cloned() else {
            return false;
        };
        if !message.from_me || message.status == MessageStatus::Deleted {
            return false;
        }

        self.compose_mode = ComposeMode::Edit {
            message_id: message.id,
        };
        self.composer_text = message.text;
        self.cursor_pos = self.composer_text.len();
        self.selected_range = None;
        true
    }

    pub fn clear_composition(&mut self) {
        self.compose_mode = ComposeMode::New;
        self.composer_text.clear();
        self.cursor_pos = 0;
        self.selected_range = None;
    }

    pub fn focus_input(&mut self, target: InputTarget) {
        self.active_input = target;
        self.clear_selection();
        self.cursor_pos = self.active_text().len();
    }

    pub fn active_text(&self) -> &str {
        match self.active_input {
            InputTarget::Composer => &self.composer_text,
        }
    }

    fn active_text_mut(&mut self) -> &mut String {
        match self.active_input {
            InputTarget::Composer => &mut self.composer_text,
        }
    }

    pub fn insert_char(&mut self, c: char) {
        self.replace_selection("");
        self.clamp_cursor();
        let cursor_pos = self.cursor_pos;
        self.active_text_mut().insert(cursor_pos, c);
        self.cursor_pos = cursor_pos + c.len_utf8();
    }

    pub fn insert_str(&mut self, text: &str) {
        self.replace_selection("");
        self.clamp_cursor();
        let cursor_pos = self.cursor_pos;
        self.active_text_mut().insert_str(cursor_pos, text);
        self.cursor_pos = cursor_pos + text.len();
    }

    pub fn select_all(&mut self) {
        self.selected_range = Some(0..self.active_text().len());
        self.cursor_pos = self.active_text().len();
    }

    pub fn clear_selection(&mut self) {
        self.selected_range = None;
    }

    pub fn replace_selection(&mut self, replacement: &str) -> bool {
        let Some(range) = self.selected_range.take() else {
            return false;
        };

        if range.end > self.active_text().len() {
            self.cursor_pos = self.active_text().len();
            return false;
        }

        self.active_text_mut()
            .replace_range(range.clone(), replacement);
        self.cursor_pos = range.start + replacement.len();
        true
    }

    pub fn backspace(&mut self) {
        if self.replace_selection("") {
            return;
        }

        self.clamp_cursor();
        if self.cursor_pos > 0 {
            let cursor_pos = self.cursor_pos - 1;
            self.active_text_mut().remove(cursor_pos);
            self.cursor_pos = cursor_pos;
        }
    }

    pub fn delete(&mut self) {
        if self.replace_selection("") {
            return;
        }

        self.clamp_cursor();
        let cursor_pos = self.cursor_pos;
        if cursor_pos < self.active_text().len() {
            self.active_text_mut().remove(cursor_pos);
        }
    }

    pub fn move_left(&mut self) {
        if let Some(range) = self.selected_range.take() {
            self.cursor_pos = range.start;
        } else if self.cursor_pos > 0 {
            self.cursor_pos -= 1;
        }
    }

    pub fn move_right(&mut self) {
        if let Some(range) = self.selected_range.take() {
            self.cursor_pos = range.end;
        } else if self.cursor_pos < self.active_text().len() {
            self.cursor_pos += 1;
        }
    }

    pub fn move_home(&mut self) {
        self.clear_selection();
        self.cursor_pos = 0;
    }

    pub fn move_end(&mut self) {
        self.clear_selection();
        self.cursor_pos = self.active_text().len();
    }

    fn clamp_cursor(&mut self) {
        self.cursor_pos = self.cursor_pos.min(self.active_text().len());
    }

    fn merge_text_message_with_unread(&mut self, message: TextMessage, count_unread: bool) -> bool {
        let key = message_key(&message.chat_jid, &message.id, &message.sender);
        if !self.seen_messages.insert(key) {
            return false;
        }

        self.ensure_chat(&message.chat_jid, None, is_group_jid(&message.chat_jid));

        if count_unread
            && !message.from_me
            && self.selected_chat.as_deref() != Some(message.chat_jid.as_str())
        {
            if let Some(chat) = self
                .chats
                .iter_mut()
                .find(|chat| chat.jid == message.chat_jid)
            {
                chat.unread_count = chat.unread_count.saturating_add(1);
            }
        }

        let chat_jid = message.chat_jid.clone();
        self.messages.push(message);
        self.messages.sort_by(|left, right| {
            left.timestamp
                .cmp(&right.timestamp)
                .then_with(|| left.id.cmp(&right.id))
        });

        self.refresh_chat_summary(&chat_jid);

        if self.selected_chat.is_none() {
            if let Some(first_chat) = self.chats.first() {
                self.selected_chat = Some(first_chat.jid.clone());
            }
        }

        true
    }

    fn ensure_chat(&mut self, jid: &str, title: Option<String>, is_group: bool) {
        if let Some(chat) = self.chats.iter_mut().find(|chat| chat.jid == jid) {
            if let Some(title) = title.filter(|title| !title.trim().is_empty()) {
                chat.title = title;
            }
            chat.is_group |= is_group;
            return;
        }

        let title = title
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| chat_title_from_jid(jid));
        self.chats
            .push(ChatSummary::new(jid.to_string(), title, is_group));
    }

    fn refresh_chat_summary(&mut self, chat_jid: &str) {
        let Some(last) = self
            .messages
            .iter()
            .filter(|message| message.chat_jid == chat_jid)
            .max_by(|left, right| {
                left.timestamp
                    .cmp(&right.timestamp)
                    .then_with(|| left.id.cmp(&right.id))
            })
            .cloned()
        else {
            return;
        };

        if let Some(chat) = self.chats.iter_mut().find(|chat| chat.jid == chat_jid) {
            chat.last_message = Some(last.text);
            chat.last_timestamp = last.timestamp;
        }
        self.sort_chats();
    }

    fn sort_chats(&mut self) {
        self.chats.sort_by(|left, right| {
            right
                .last_timestamp
                .cmp(&left.last_timestamp)
                .then_with(|| left.title.cmp(&right.title))
        });
    }
}

pub struct WhatsAppViewer {
    pub focus_handle: FocusHandle,
    pub state: ConnectionState,
    pub qr_code: Option<String>,
    pub qr_matrix: Option<QrMatrix>,
    pub qr_render_error: Option<String>,
    pub qr_timeout_secs: Option<u64>,
    pub chat: ChatStore,
    pub command_status: Option<String>,
    events_rx: Receiver<AppEvent>,
    command_tx: RuntimeCommandSender,
    worker_finished: bool,
}

impl WhatsAppViewer {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let (events_tx, events_rx) = mpsc::channel();
        let command_tx = runtime::spawn_runtime(RuntimeConfig::default(), events_tx);
        Self::start_event_loop(cx);

        Self {
            focus_handle: cx.focus_handle(),
            state: ConnectionState::Starting,
            qr_code: None,
            qr_matrix: None,
            qr_render_error: None,
            qr_timeout_secs: None,
            chat: ChatStore::default(),
            command_status: None,
            events_rx,
            command_tx,
            worker_finished: false,
        }
    }

    pub fn send_composer(&mut self) {
        let text = self.chat.composer_text.trim().to_string();
        if text.is_empty() {
            return;
        }

        let Some(chat_jid) = self.chat.selected_chat.clone() else {
            self.command_status = Some("Select a chat before sending".to_string());
            return;
        };

        let command = match self.chat.compose_mode.clone() {
            ComposeMode::New => RuntimeCommand::SendText { chat_jid, text },
            ComposeMode::Reply(quoted_message) => RuntimeCommand::ReplyText {
                chat_jid,
                quoted_message,
                text,
            },
            ComposeMode::Edit { message_id } => RuntimeCommand::EditText {
                chat_jid,
                message_id,
                text,
            },
        };

        match self.command_tx.send(command) {
            Ok(()) => {
                self.chat.clear_composition();
                self.command_status = Some("Sending".to_string());
            }
            Err(error) => {
                self.command_status = Some(format!("Runtime command failed: {error}"));
            }
        }
    }

    pub fn delete_selected_message(&mut self) {
        let Some(chat_jid) = self.chat.selected_chat.clone() else {
            return;
        };
        let Some(message) = self.chat.selected_message().cloned() else {
            return;
        };
        if !message.from_me || message.status == MessageStatus::Deleted {
            return;
        }

        match self.command_tx.send(RuntimeCommand::DeleteMessage {
            chat_jid,
            message_id: message.id,
        }) {
            Ok(()) => {
                self.command_status = Some("Deleting".to_string());
            }
            Err(error) => {
                self.command_status = Some(format!("Runtime command failed: {error}"));
            }
        }
    }

    fn start_event_loop(cx: &mut Context<Self>) {
        cx.spawn(async |this, cx| loop {
            let is_alive = cx
                .update(|cx| {
                    this.update(cx, |viewer, cx| {
                        if viewer.drain_events() {
                            cx.notify();
                        }
                    })
                    .is_ok()
                })
                .unwrap_or(false);

            if !is_alive {
                break;
            }

            Timer::after(Duration::from_millis(100)).await;
        })
        .detach();
    }

    fn drain_events(&mut self) -> bool {
        let mut changed = false;

        loop {
            match self.events_rx.try_recv() {
                Ok(event) => {
                    self.apply_event(event);
                    changed = true;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if !self.worker_finished {
                        self.worker_finished = true;
                        if !matches!(
                            self.state,
                            ConnectionState::LoggedOut(_) | ConnectionState::Error(_)
                        ) {
                            self.state = ConnectionState::Stopped;
                        }
                        changed = true;
                    }
                    break;
                }
            }
        }

        changed
    }

    fn apply_event(&mut self, event: AppEvent) {
        match event {
            AppEvent::Qr { code, timeout_secs } => {
                self.qr_timeout_secs = Some(timeout_secs);
                match qr::render_qr_matrix(&code) {
                    Ok(matrix) => {
                        self.qr_matrix = Some(matrix);
                        self.qr_render_error = None;
                    }
                    Err(error) => {
                        self.qr_matrix = None;
                        self.qr_render_error = Some(format!("QR render failed: {error}"));
                    }
                }
                self.qr_code = Some(code);
                self.state = ConnectionState::WaitingForQr;
            }
            AppEvent::Connected => {
                self.state = ConnectionState::Connected;
                self.qr_code = None;
                self.qr_matrix = None;
                self.qr_render_error = None;
                self.qr_timeout_secs = None;
            }
            AppEvent::LoggedOut { reason } => {
                self.state = ConnectionState::LoggedOut(reason);
                self.qr_code = None;
                self.qr_matrix = None;
                self.qr_render_error = None;
                self.qr_timeout_secs = None;
            }
            AppEvent::Error { message } => {
                self.state = ConnectionState::Error(message);
            }
            AppEvent::HistoryChat(chat) => {
                let count = self.chat.import_history_chat(chat);
                self.command_status = Some(format!("Imported {count} messages"));
            }
            AppEvent::TextMessage(message) => {
                self.chat.merge_text_message(message);
            }
            AppEvent::GroupMetadata { groups } => {
                self.chat.apply_group_metadata(groups);
            }
            AppEvent::MessageEdited {
                chat_jid,
                message_id,
                text,
            } => {
                if self.chat.apply_edit(&chat_jid, &message_id, text) {
                    self.command_status = Some("Edited".to_string());
                }
            }
            AppEvent::MessageDeleted {
                chat_jid,
                message_id,
            } => {
                if self.chat.apply_delete(&chat_jid, &message_id) {
                    self.chat.selected_message = None;
                    self.command_status = Some("Deleted".to_string());
                }
            }
            AppEvent::CommandFailed { action, message } => {
                self.command_status = Some(format!("{action} failed: {message}"));
            }
        }
    }
}

impl Focusable for WhatsAppViewer {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

fn message_key(chat_jid: &str, id: &str, sender: &str) -> String {
    format!("{chat_jid}\0{id}\0{sender}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(chat_jid: &str, id: &str, sender: &str, from_me: bool, text: &str) -> TextMessage {
        TextMessage {
            id: id.to_string(),
            chat_jid: chat_jid.to_string(),
            sender: sender.to_string(),
            sender_display_name: if from_me {
                "Me".to_string()
            } else {
                chat_title_from_jid(sender)
            },
            from_me,
            timestamp: 10,
            text: text.to_string(),
            status: if from_me {
                MessageStatus::Sent
            } else {
                MessageStatus::Received
            },
        }
    }

    #[test]
    fn history_import_creates_chats_and_text_messages() {
        let mut store = ChatStore::default();

        let imported = store.import_history_chat(IncomingChat {
            jid: "123@s.whatsapp.net".to_string(),
            title: Some("Ada".to_string()),
            is_group: false,
            unread_count: 2,
            messages: vec![message(
                "123@s.whatsapp.net",
                "a",
                "123@s.whatsapp.net",
                false,
                "hi",
            )],
        });

        assert_eq!(imported, 1);
        assert_eq!(store.chats.len(), 1);
        assert_eq!(store.chats[0].title, "Ada");
        assert_eq!(store.chats[0].unread_count, 2);
        assert_eq!(store.messages.len(), 1);
        assert_eq!(store.selected_chat.as_deref(), Some("123@s.whatsapp.net"));
    }

    #[test]
    fn live_messages_merge_into_existing_chats() {
        let mut store = ChatStore::default();
        store.import_history_chat(IncomingChat {
            jid: "123@s.whatsapp.net".to_string(),
            title: Some("Ada".to_string()),
            is_group: false,
            unread_count: 0,
            messages: vec![],
        });

        assert!(store.merge_text_message(message(
            "123@s.whatsapp.net",
            "b",
            "123@s.whatsapp.net",
            false,
            "live"
        )));

        assert_eq!(store.chats.len(), 1);
        assert_eq!(store.messages.len(), 1);
        assert_eq!(store.chats[0].last_message.as_deref(), Some("live"));
    }

    #[test]
    fn duplicate_message_ids_are_ignored_for_same_chat_and_sender() {
        let mut store = ChatStore::default();
        let first = message(
            "123@s.whatsapp.net",
            "same",
            "123@s.whatsapp.net",
            false,
            "one",
        );
        let duplicate = message(
            "123@s.whatsapp.net",
            "same",
            "123@s.whatsapp.net",
            false,
            "two",
        );

        assert!(store.merge_text_message(first));
        assert!(!store.merge_text_message(duplicate));

        assert_eq!(store.messages.len(), 1);
        assert_eq!(store.messages[0].text, "one");
    }

    #[test]
    fn reply_mode_keeps_sender_jid_and_display_name() {
        let mut store = ChatStore::default();
        let mut incoming = message(
            "1203630@g.us",
            "reply-target",
            "123@s.whatsapp.net",
            false,
            "hi",
        );
        incoming.sender_display_name = "Ada".to_string();

        store.merge_text_message(incoming);
        store.select_chat("1203630@g.us".to_string());
        store.select_message("reply-target".to_string());

        assert!(store.start_reply());
        let ComposeMode::Reply(quoted) = &store.compose_mode else {
            panic!("expected reply mode");
        };
        assert_eq!(quoted.sender, "123@s.whatsapp.net");
        assert_eq!(quoted.sender_display_name, "Ada");
    }

    #[test]
    fn edit_updates_the_correct_sent_message() {
        let mut store = ChatStore::default();
        store.merge_text_message(message("123@s.whatsapp.net", "mine", "me", true, "before"));
        store.merge_text_message(message(
            "123@s.whatsapp.net",
            "theirs",
            "123@s.whatsapp.net",
            false,
            "other",
        ));

        assert!(store.apply_edit("123@s.whatsapp.net", "mine", "after".to_string()));

        let edited = store
            .messages
            .iter()
            .find(|message| message.id == "mine")
            .unwrap();
        assert_eq!(edited.text, "after");
        assert_eq!(edited.status, MessageStatus::Edited);
        assert_eq!(
            store
                .messages
                .iter()
                .find(|message| message.id == "theirs")
                .unwrap()
                .text,
            "other"
        );
    }

    #[test]
    fn delete_marks_the_correct_sent_message() {
        let mut store = ChatStore::default();
        store.merge_text_message(message("123@s.whatsapp.net", "mine", "me", true, "before"));

        assert!(store.apply_delete("123@s.whatsapp.net", "mine"));

        let deleted = store
            .messages
            .iter()
            .find(|message| message.id == "mine")
            .unwrap();
        assert_eq!(deleted.status, MessageStatus::Deleted);
        assert_eq!(deleted.text, "This message was deleted");
    }

    #[test]
    fn detects_group_and_direct_chats_from_jids() {
        assert!(is_group_jid("1203630@g.us"));
        assert!(!is_group_jid("15551234567@s.whatsapp.net"));
    }
}

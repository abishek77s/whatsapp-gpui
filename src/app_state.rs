use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
    ffi::{CStr, CString},
    ops::Range,
    os::raw::{c_char, c_int},
    path::Path,
    ptr,
    sync::mpsc::{self, Receiver, TryRecvError},
    time::Duration,
};

use gpui::{
    px, App, Context, FocusHandle, Focusable, ListAlignment, ListOffset, ListState, Pixels, Timer,
    UniformListScrollHandle,
};
use libsqlite3_sys as sqlite;
use serde::{Deserialize, Serialize};

use crate::{
    model::{
        chat_title_from_jid, is_group_jid, ChatSummary, ComposeMode, GroupChatMetadata,
        IncomingChat, MessageStatus, QuotedMessage, TextMessage,
    },
    qr,
    qr::QrMatrix,
    runtime::{self, AppEvent, RuntimeCommand, RuntimeCommandSender, RuntimeConfig},
};

const CHAT_CACHE_DB_PATH: &str = "whatsapp.db";
const CHAT_CACHE_KEY: &str = "chat_store";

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollbarTarget {
    ChatList,
    MessageList,
}

#[derive(Clone, Copy, Debug)]
pub struct ScrollbarDrag {
    pub target: ScrollbarTarget,
    pub thumb_offset: Pixels,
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
    message_indices_by_chat: HashMap<String, Vec<usize>>,
    message_index_by_chat_and_id: HashMap<String, HashMap<String, usize>>,
    seen_messages: HashSet<String>,
}

#[derive(Debug, Deserialize, Serialize)]
struct PersistentChatStore {
    version: u32,
    chats: Vec<ChatSummary>,
    messages: Vec<TextMessage>,
    selected_chat: Option<String>,
}

impl Default for InputTarget {
    fn default() -> Self {
        Self::Composer
    }
}

impl ChatStore {
    fn from_persistent(persistent: PersistentChatStore) -> Self {
        let mut store = Self {
            chats: persistent.chats,
            messages: persistent.messages,
            selected_chat: persistent.selected_chat,
            ..Default::default()
        };

        store.sort_messages();
        store.rebuild_message_index();
        store.rebuild_seen_messages();
        store.sort_chats();
        if store
            .selected_chat
            .as_deref()
            .is_some_and(|jid| !store.chats.iter().any(|chat| chat.jid == jid))
        {
            store.selected_chat = None;
        }
        store.select_first_chat_if_needed();
        store
    }

    fn to_persistent(&self) -> PersistentChatStore {
        PersistentChatStore {
            version: 1,
            chats: self.chats.clone(),
            messages: self.messages.clone(),
            selected_chat: self.selected_chat.clone(),
        }
    }

    pub fn import_history_chat(&mut self, chat: IncomingChat) -> usize {
        let IncomingChat {
            jid: chat_jid,
            title,
            is_group,
            unread_count,
            messages,
        } = chat;
        let title = title
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| chat_title_from_jid(&chat_jid));
        self.ensure_chat(&chat_jid, Some(title), is_group);

        let mut imported = 0;
        for message in messages {
            let key = message_key(&message.chat_jid, &message.id, &message.sender);
            if self.seen_messages.insert(key) {
                self.messages.push(message);
                imported += 1;
            }
        }

        if imported > 0 {
            self.sort_messages();
            self.rebuild_message_index();
            self.refresh_chat_summary(&chat_jid);
            self.select_first_chat_if_needed();
        }

        if let Some(summary) = self
            .chats
            .iter_mut()
            .find(|summary| summary.jid == chat_jid)
        {
            summary.unread_count = unread_count;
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
        let Some(index) = self.message_index(chat_jid, message_id) else {
            return false;
        };
        let message = &mut self.messages[index];

        message.text = text;
        message.status = MessageStatus::Edited;
        self.refresh_chat_summary(chat_jid);
        true
    }

    pub fn apply_delete(&mut self, chat_jid: &str, message_id: &str) -> bool {
        let Some(index) = self.message_index(chat_jid, message_id) else {
            return false;
        };
        let message = &mut self.messages[index];

        message.text = "This message was deleted".to_string();
        message.status = MessageStatus::Deleted;
        self.refresh_chat_summary(chat_jid);
        true
    }

    pub fn mark_message_sent(
        &mut self,
        chat_jid: &str,
        local_id: &str,
        message_id: String,
        sender: Option<String>,
    ) -> bool {
        let Some(index) = self.message_index(chat_jid, local_id) else {
            return false;
        };

        if let Some(existing_index) = self.message_index(chat_jid, &message_id) {
            if existing_index != index {
                self.messages.remove(index);
                if self.selected_message.as_deref() == Some(local_id) {
                    self.selected_message = Some(message_id);
                }
                self.rebuild_message_index();
                self.rebuild_seen_messages();
                self.refresh_chat_summary(chat_jid);
                return true;
            }
        }

        self.messages[index].id = message_id.clone();
        if let Some(sender) = sender.filter(|sender| !sender.trim().is_empty()) {
            self.messages[index].sender = sender;
        }
        self.messages[index].status = MessageStatus::Sent;
        if self.selected_message.as_deref() == Some(local_id) {
            self.selected_message = Some(message_id);
        }
        self.rebuild_message_index();
        self.rebuild_seen_messages();
        self.refresh_chat_summary(chat_jid);
        true
    }

    pub fn mark_message_failed(&mut self, chat_jid: &str, local_id: &str, error: String) -> bool {
        let Some(index) = self.message_index(chat_jid, local_id) else {
            return false;
        };

        self.messages[index].status = MessageStatus::Failed(error);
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
        let index = self.message_index(chat_jid, message_id)?;
        self.messages.get(index)
    }

    pub fn selected_message_count(&self) -> usize {
        self.selected_chat
            .as_deref()
            .and_then(|chat_jid| self.message_indices_by_chat.get(chat_jid))
            .map_or(0, Vec::len)
    }

    pub fn selected_message_at(&self, index: usize) -> Option<&TextMessage> {
        let chat_jid = self.selected_chat.as_deref()?;
        let message_index = self.message_indices_by_chat.get(chat_jid)?.get(index)?;
        self.messages.get(*message_index)
    }

    pub fn message_position(&self, chat_jid: &str, message_id: &str) -> Option<usize> {
        self.message_indices_by_chat
            .get(chat_jid)?
            .iter()
            .enumerate()
            .find_map(|(position, index)| {
                (self.messages.get(*index)?.id == message_id).then_some(position)
            })
    }

    pub fn messages_for_selected_chat(&self) -> Vec<&TextMessage> {
        let Some(chat_jid) = self.selected_chat.as_deref() else {
            return Vec::new();
        };

        self.message_indices_by_chat
            .get(chat_jid)
            .into_iter()
            .flatten()
            .filter_map(|index| self.messages.get(*index))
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
        self.insert_message_sorted(message);
        self.rebuild_message_index();

        self.refresh_chat_summary(&chat_jid);
        self.select_first_chat_if_needed();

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
            .message_indices_by_chat
            .get(chat_jid)
            .and_then(|indices| indices.last())
            .and_then(|index| self.messages.get(*index))
        else {
            return;
        };

        if let Some(chat) = self.chats.iter_mut().find(|chat| chat.jid == chat_jid) {
            chat.last_message = Some(last.text.clone());
            chat.last_timestamp = last.timestamp;
        }
        self.sort_chats();
    }

    fn message_index(&self, chat_jid: &str, message_id: &str) -> Option<usize> {
        self.message_index_by_chat_and_id
            .get(chat_jid)?
            .get(message_id)
            .copied()
    }

    fn sort_messages(&mut self) {
        self.messages.sort_by(compare_messages);
    }

    fn insert_message_sorted(&mut self, message: TextMessage) {
        let index = self
            .messages
            .binary_search_by(|existing| compare_messages(existing, &message))
            .unwrap_or_else(|index| index);
        self.messages.insert(index, message);
    }

    fn rebuild_message_index(&mut self) {
        self.message_indices_by_chat.clear();
        self.message_index_by_chat_and_id.clear();
        for (index, message) in self.messages.iter().enumerate() {
            self.message_indices_by_chat
                .entry(message.chat_jid.clone())
                .or_default()
                .push(index);
            self.message_index_by_chat_and_id
                .entry(message.chat_jid.clone())
                .or_default()
                .entry(message.id.clone())
                .or_insert(index);
        }
    }

    fn rebuild_seen_messages(&mut self) {
        self.seen_messages.clear();
        for message in &self.messages {
            self.seen_messages
                .insert(message_key(&message.chat_jid, &message.id, &message.sender));
        }
    }

    fn select_first_chat_if_needed(&mut self) {
        if self.selected_chat.is_none() {
            if let Some(first_chat) = self.chats.first() {
                self.selected_chat = Some(first_chat.jid.clone());
            }
        }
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

fn compare_messages(left: &TextMessage, right: &TextMessage) -> Ordering {
    left.timestamp
        .cmp(&right.timestamp)
        .then_with(|| left.id.cmp(&right.id))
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
    pub chat_list_scroll_handle: UniformListScrollHandle,
    pub message_list_state: ListState,
    pub scrollbar_drag: Option<ScrollbarDrag>,
    rendered_message_chat: Option<String>,
    events_rx: Receiver<AppEvent>,
    command_tx: RuntimeCommandSender,
    worker_finished: bool,
}

impl WhatsAppViewer {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let (events_tx, events_rx) = mpsc::channel();
        let command_tx = runtime::spawn_runtime(RuntimeConfig::default(), events_tx);
        let (chat, command_status) = match load_chat_cache(CHAT_CACHE_DB_PATH) {
            Ok(Some(chat)) => (chat, Some("Loaded cached chats".to_string())),
            Ok(None) => (ChatStore::default(), None),
            Err(error) => (
                ChatStore::default(),
                Some(format!("Chat cache load failed: {error}")),
            ),
        };
        Self::start_event_loop(cx);

        Self {
            focus_handle: cx.focus_handle(),
            state: ConnectionState::Starting,
            qr_code: None,
            qr_matrix: None,
            qr_render_error: None,
            qr_timeout_secs: None,
            chat,
            command_status,
            chat_list_scroll_handle: UniformListScrollHandle::new(),
            message_list_state: ListState::new(0, ListAlignment::Bottom, px(600.0)),
            scrollbar_drag: None,
            rendered_message_chat: None,
            events_rx,
            command_tx,
            worker_finished: false,
        }
    }

    pub fn sync_scroll_lists(&mut self) {
        let message_count = self.chat.selected_message_count();
        if self.rendered_message_chat.as_deref() != self.chat.selected_chat.as_deref() {
            self.message_list_state.reset(message_count);
            self.rendered_message_chat = self.chat.selected_chat.clone();
        } else {
            sync_list_count(&self.message_list_state, message_count);
        }
    }

    pub fn select_chat(&mut self, jid: String) {
        self.chat.select_chat(jid);
        self.save_chat_cache();
    }

    pub fn scroll_to_latest_messages(&mut self) {
        self.message_list_state.scroll_to(ListOffset {
            item_ix: self.chat.selected_message_count(),
            offset_in_item: px(0.0),
        });
    }

    fn invalidate_message_row(&mut self, chat_jid: &str, message_id: &str) {
        if self.chat.selected_chat.as_deref() != Some(chat_jid) {
            return;
        }

        if let Some(index) = self.chat.message_position(chat_jid, message_id) {
            self.message_list_state.splice(index..index + 1, 1);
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
        let should_persist = match event {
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
                false
            }
            AppEvent::Connected => {
                self.state = ConnectionState::Connected;
                self.qr_code = None;
                self.qr_matrix = None;
                self.qr_render_error = None;
                self.qr_timeout_secs = None;
                false
            }
            AppEvent::LoggedOut { reason } => {
                self.state = ConnectionState::LoggedOut(reason);
                self.qr_code = None;
                self.qr_matrix = None;
                self.qr_render_error = None;
                self.qr_timeout_secs = None;
                false
            }
            AppEvent::Error { message } => {
                self.state = ConnectionState::Error(message);
                false
            }
            AppEvent::HistoryChat(chat) => {
                let chat_jid = chat.jid.clone();
                let count = self.chat.import_history_chat(chat);
                if count > 0 && self.chat.selected_chat.as_deref() == Some(chat_jid.as_str()) {
                    self.message_list_state
                        .reset(self.chat.selected_message_count());
                }
                self.command_status = Some(format!("Imported {count} messages"));
                true
            }
            AppEvent::TextMessage(message) => {
                let chat_jid = message.chat_jid.clone();
                let message_id = message.id.clone();
                let selected = self.chat.selected_chat.as_deref() == Some(chat_jid.as_str());
                let merged = self.chat.merge_text_message(message);
                if merged && selected {
                    let index = self
                        .chat
                        .message_position(&chat_jid, &message_id)
                        .unwrap_or_else(|| self.message_list_state.item_count());
                    self.message_list_state.splice(index..index, 1);
                }
                merged
            }
            AppEvent::GroupMetadata { groups } => {
                self.chat.apply_group_metadata(groups);
                true
            }
            AppEvent::MessageEdited {
                chat_jid,
                message_id,
                text,
            } => {
                let applied = self.chat.apply_edit(&chat_jid, &message_id, text);
                if applied {
                    self.invalidate_message_row(&chat_jid, &message_id);
                    self.command_status = Some("Edited".to_string());
                }
                applied
            }
            AppEvent::MessageSent {
                chat_jid,
                local_id,
                message_id,
                sender,
            } => {
                let selected = self.chat.selected_chat.as_deref() == Some(chat_jid.as_str());
                let previous_count = self.chat.selected_message_count();
                let applied =
                    self.chat
                        .mark_message_sent(&chat_jid, &local_id, message_id.clone(), sender);
                if applied {
                    if selected && self.chat.selected_message_count() != previous_count {
                        self.message_list_state
                            .reset(self.chat.selected_message_count());
                    } else {
                        self.invalidate_message_row(&chat_jid, &message_id);
                    }
                    self.command_status = Some("Sent".to_string());
                }
                applied
            }
            AppEvent::MessageSendFailed {
                chat_jid,
                local_id,
                message,
            } => {
                let applied = self
                    .chat
                    .mark_message_failed(&chat_jid, &local_id, message.clone());
                if applied {
                    self.invalidate_message_row(&chat_jid, &local_id);
                    self.command_status = Some(format!("Send failed: {message}"));
                }
                applied
            }
            AppEvent::MessageDeleted {
                chat_jid,
                message_id,
            } => {
                let applied = self.chat.apply_delete(&chat_jid, &message_id);
                if applied {
                    self.invalidate_message_row(&chat_jid, &message_id);
                    self.chat.selected_message = None;
                    self.command_status = Some("Deleted".to_string());
                }
                applied
            }
            AppEvent::CommandFailed { action, message } => {
                self.command_status = Some(format!("{action} failed: {message}"));
                false
            }
        };

        if should_persist {
            self.save_chat_cache();
        }
    }

    fn save_chat_cache(&mut self) {
        if let Err(error) = save_chat_cache(CHAT_CACHE_DB_PATH, &self.chat) {
            self.command_status = Some(format!("Chat cache save failed: {error}"));
        }
    }
}

fn load_chat_cache(path: impl AsRef<Path>) -> Result<Option<ChatStore>, String> {
    let db = SqliteConnection::open(path.as_ref())?;
    db.ensure_cache_table()?;
    let Some(data) = db.load_cache(CHAT_CACHE_KEY)? else {
        return Ok(None);
    };

    let persistent =
        serde_json::from_slice::<PersistentChatStore>(&data).map_err(|error| error.to_string())?;
    Ok(Some(ChatStore::from_persistent(persistent)))
}

fn save_chat_cache(path: impl AsRef<Path>, chat: &ChatStore) -> Result<(), String> {
    let db = SqliteConnection::open(path.as_ref())?;
    db.ensure_cache_table()?;
    let data =
        serde_json::to_vec_pretty(&chat.to_persistent()).map_err(|error| error.to_string())?;
    db.save_cache(CHAT_CACHE_KEY, &data)
}

struct SqliteConnection {
    raw: *mut sqlite::sqlite3,
}

impl SqliteConnection {
    fn open(path: &Path) -> Result<Self, String> {
        let path = CString::new(path.to_string_lossy().as_bytes())
            .map_err(|_| "SQLite path contains a NUL byte".to_string())?;
        let mut raw = ptr::null_mut();
        let flags = sqlite::SQLITE_OPEN_READWRITE
            | sqlite::SQLITE_OPEN_CREATE
            | sqlite::SQLITE_OPEN_FULLMUTEX;
        let result =
            unsafe { sqlite::sqlite3_open_v2(path.as_ptr(), &mut raw, flags, ptr::null()) };
        if result != sqlite::SQLITE_OK {
            let message = sqlite_error(raw);
            if !raw.is_null() {
                unsafe {
                    sqlite::sqlite3_close(raw);
                }
            }
            return Err(message);
        }
        Ok(Self { raw })
    }

    fn ensure_cache_table(&self) -> Result<(), String> {
        self.execute(
            "CREATE TABLE IF NOT EXISTS app_cache (
                key TEXT PRIMARY KEY NOT NULL,
                value BLOB NOT NULL,
                updated_at INTEGER NOT NULL DEFAULT (unixepoch())
            )",
        )
    }

    fn load_cache(&self, key: &str) -> Result<Option<Vec<u8>>, String> {
        let statement = self.prepare("SELECT value FROM app_cache WHERE key = ?1")?;
        statement.bind_text(1, key)?;

        match statement.step()? {
            sqlite::SQLITE_ROW => statement.column_blob(0).map(Some),
            sqlite::SQLITE_DONE => Ok(None),
            code => Err(format!("SQLite query failed with code {code}")),
        }
    }

    fn save_cache(&self, key: &str, data: &[u8]) -> Result<(), String> {
        let statement = self.prepare(
            "INSERT INTO app_cache (key, value, updated_at)
             VALUES (?1, ?2, unixepoch())
             ON CONFLICT(key) DO UPDATE SET
                value = excluded.value,
                updated_at = excluded.updated_at",
        )?;
        statement.bind_text(1, key)?;
        statement.bind_blob(2, data)?;

        match statement.step()? {
            sqlite::SQLITE_DONE => Ok(()),
            code => Err(format!("SQLite write failed with code {code}")),
        }
    }

    fn execute(&self, sql: &str) -> Result<(), String> {
        let sql =
            CString::new(sql).map_err(|_| "SQLite statement contains a NUL byte".to_string())?;
        let mut error = ptr::null_mut();
        let result = unsafe {
            sqlite::sqlite3_exec(self.raw, sql.as_ptr(), None, ptr::null_mut(), &mut error)
        };
        if result == sqlite::SQLITE_OK {
            return Ok(());
        }

        let message = if error.is_null() {
            sqlite_error(self.raw)
        } else {
            let message = unsafe { CStr::from_ptr(error) }
                .to_string_lossy()
                .into_owned();
            unsafe {
                sqlite::sqlite3_free(error.cast());
            }
            message
        };
        Err(message)
    }

    fn prepare(&self, sql: &str) -> Result<SqliteStatement<'_>, String> {
        let sql =
            CString::new(sql).map_err(|_| "SQLite statement contains a NUL byte".to_string())?;
        let mut raw = ptr::null_mut();
        let result = unsafe {
            sqlite::sqlite3_prepare_v2(self.raw, sql.as_ptr(), -1, &mut raw, ptr::null_mut())
        };
        if result != sqlite::SQLITE_OK {
            return Err(sqlite_error(self.raw));
        }
        Ok(SqliteStatement {
            raw,
            connection: self,
        })
    }
}

impl Drop for SqliteConnection {
    fn drop(&mut self) {
        unsafe {
            sqlite::sqlite3_close(self.raw);
        }
    }
}

struct SqliteStatement<'db> {
    raw: *mut sqlite::sqlite3_stmt,
    connection: &'db SqliteConnection,
}

impl SqliteStatement<'_> {
    fn bind_text(&self, index: c_int, value: &str) -> Result<(), String> {
        let value =
            CString::new(value).map_err(|_| "SQLite text value contains a NUL byte".to_string())?;
        let result = unsafe {
            sqlite::sqlite3_bind_text(
                self.raw,
                index,
                value.as_ptr(),
                -1,
                sqlite::SQLITE_TRANSIENT(),
            )
        };
        self.check(result)
    }

    fn bind_blob(&self, index: c_int, value: &[u8]) -> Result<(), String> {
        let length: c_int = value
            .len()
            .try_into()
            .map_err(|_| "SQLite blob value is too large".to_string())?;
        let result = unsafe {
            sqlite::sqlite3_bind_blob(
                self.raw,
                index,
                value.as_ptr().cast(),
                length,
                sqlite::SQLITE_TRANSIENT(),
            )
        };
        self.check(result)
    }

    fn step(&self) -> Result<c_int, String> {
        let result = unsafe { sqlite::sqlite3_step(self.raw) };
        match result {
            sqlite::SQLITE_ROW | sqlite::SQLITE_DONE => Ok(result),
            code => Err(format!(
                "{} (code {code})",
                sqlite_error(self.connection.raw)
            )),
        }
    }

    fn column_blob(&self, index: c_int) -> Result<Vec<u8>, String> {
        let length = unsafe { sqlite::sqlite3_column_bytes(self.raw, index) };
        if length < 0 {
            return Err("SQLite returned a negative blob length".to_string());
        }
        let data = unsafe { sqlite::sqlite3_column_blob(self.raw, index) };
        if data.is_null() {
            return Ok(Vec::new());
        }
        let length: usize = length
            .try_into()
            .map_err(|_| "SQLite blob length is too large".to_string())?;
        let bytes = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), length) };
        Ok(bytes.to_vec())
    }

    fn check(&self, result: c_int) -> Result<(), String> {
        if result == sqlite::SQLITE_OK {
            Ok(())
        } else {
            Err(sqlite_error(self.connection.raw))
        }
    }
}

impl Drop for SqliteStatement<'_> {
    fn drop(&mut self) {
        unsafe {
            sqlite::sqlite3_finalize(self.raw);
        }
    }
}

fn sqlite_error(raw: *mut sqlite::sqlite3) -> String {
    if raw.is_null() {
        return "SQLite error".to_string();
    }
    let message = unsafe { sqlite::sqlite3_errmsg(raw) };
    if message.is_null() {
        "SQLite error".to_string()
    } else {
        unsafe { CStr::from_ptr(message.cast::<c_char>()) }
            .to_string_lossy()
            .into_owned()
    }
}

fn sync_list_count(state: &ListState, new_count: usize) {
    let old_count = state.item_count();
    if new_count > old_count {
        state.splice(old_count..old_count, new_count - old_count);
    } else if new_count < old_count {
        state.splice(new_count..old_count, 0);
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
    fn pending_sent_message_is_reconciled_to_server_id() {
        let mut store = ChatStore::default();
        let mut pending = message("123@s.whatsapp.net", "local-1", "me", true, "hello");
        pending.status = MessageStatus::Sending;
        store.merge_text_message(pending);
        store.select_chat("123@s.whatsapp.net".to_string());
        store.select_message("local-1".to_string());

        assert!(store.mark_message_sent(
            "123@s.whatsapp.net",
            "local-1",
            "server-1".to_string(),
            Some("15551234567@s.whatsapp.net".to_string())
        ));

        assert_eq!(store.messages.len(), 1);
        assert_eq!(store.messages[0].id, "server-1");
        assert_eq!(store.messages[0].sender, "15551234567@s.whatsapp.net");
        assert_eq!(store.messages[0].status, MessageStatus::Sent);
        assert_eq!(store.selected_message.as_deref(), Some("server-1"));
        assert!(store
            .message_index("123@s.whatsapp.net", "local-1")
            .is_none());
        assert!(store
            .message_index("123@s.whatsapp.net", "server-1")
            .is_some());
    }

    #[test]
    fn pending_sent_message_collapses_if_server_echo_arrived_first() {
        let mut store = ChatStore::default();
        let mut pending = message("123@s.whatsapp.net", "local-1", "me", true, "hello");
        pending.status = MessageStatus::Sending;
        store.merge_text_message(pending);
        store.merge_text_message(message(
            "123@s.whatsapp.net",
            "server-1",
            "15551234567@s.whatsapp.net",
            true,
            "hello",
        ));
        store.select_chat("123@s.whatsapp.net".to_string());
        store.select_message("local-1".to_string());

        assert!(store.mark_message_sent(
            "123@s.whatsapp.net",
            "local-1",
            "server-1".to_string(),
            Some("15551234567@s.whatsapp.net".to_string())
        ));

        assert_eq!(store.messages.len(), 1);
        assert_eq!(store.messages[0].id, "server-1");
        assert_eq!(store.selected_message.as_deref(), Some("server-1"));
    }

    #[test]
    fn pending_send_failure_marks_message_failed() {
        let mut store = ChatStore::default();
        let mut pending = message("123@s.whatsapp.net", "local-1", "me", true, "hello");
        pending.status = MessageStatus::Sending;
        store.merge_text_message(pending);

        assert!(store.mark_message_failed(
            "123@s.whatsapp.net",
            "local-1",
            "network down".to_string()
        ));

        assert_eq!(
            store.messages[0].status,
            MessageStatus::Failed("network down".to_string())
        );
        assert!(store
            .message_index("123@s.whatsapp.net", "local-1")
            .is_some());
    }

    #[test]
    fn sqlite_chat_cache_round_trips_messages_and_rebuilds_indexes() {
        let path = std::env::temp_dir().join(format!(
            "whatsapp-text-viewer-cache-{}.db",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        let mut store = ChatStore::default();
        let cached_message = message(
            "123@s.whatsapp.net",
            "cached",
            "123@s.whatsapp.net",
            false,
            "hi",
        );

        store.import_history_chat(IncomingChat {
            jid: "123@s.whatsapp.net".to_string(),
            title: Some("Ada".to_string()),
            is_group: false,
            unread_count: 0,
            messages: vec![cached_message.clone()],
        });
        store.select_chat("123@s.whatsapp.net".to_string());

        save_chat_cache(&path, &store).unwrap();
        let mut loaded = load_chat_cache(&path).unwrap().unwrap();
        let _ = std::fs::remove_file(path);

        assert_eq!(loaded.chats.len(), 1);
        assert_eq!(loaded.messages.len(), 1);
        assert_eq!(loaded.selected_chat.as_deref(), Some("123@s.whatsapp.net"));
        assert_eq!(loaded.selected_message_count(), 1);
        assert!(!loaded.merge_text_message(cached_message));
        assert_eq!(loaded.messages.len(), 1);
    }

    #[test]
    fn detects_group_and_direct_chats_from_jids() {
        assert!(is_group_jid("1203630@g.us"));
        assert!(!is_group_jid("15551234567@s.whatsapp.net"));
    }
}

use std::{
    collections::HashSet,
    sync::{
        mpsc::{self, Receiver},
        Arc,
    },
};

use gpui::{
    px, App, Context, FocusHandle, Focusable, Image, ListAlignment, ListOffset, ListState,
    UniformListScrollHandle,
};

use crate::{
    model::{ComposeMode, MessageStatus, TextMessage},
    qr::QrMatrix,
    runtime::{self, AppEvent, RuntimeCommand, RuntimeCommandSender, RuntimeConfig},
};

use super::{
    cache::{load_chat_cache, save_chat_cache, CHAT_CACHE_DB_PATH},
    chat_store::ChatStore,
    media_cache::UiImageCache,
    ConnectionState, ScrollbarDrag,
};

const PROFILE_PICTURE_SYNC_BATCH_SIZE: usize = 25;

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
    profile_picture_images: UiImageCache,
    message_media_images: UiImageCache,
    rendered_message_chat: Option<String>,
    pub(super) events_rx: Receiver<AppEvent>,
    pub(super) command_tx: RuntimeCommandSender,
    pub(super) contact_name_sync_requested: bool,
    pub(super) requested_profile_pictures: HashSet<String>,
    pub(super) worker_finished: bool,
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
        let profile_picture_images = preloaded_profile_picture_images(&chat);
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
            profile_picture_images,
            message_media_images: UiImageCache::default(),
            rendered_message_chat: None,
            events_rx,
            command_tx,
            contact_name_sync_requested: false,
            requested_profile_pictures: HashSet::new(),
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

    pub(crate) fn profile_picture_image(&self, jid: &str) -> Option<Arc<Image>> {
        self.chat
            .profile_picture_media(jid)
            .map(|media| self.profile_picture_images.get_or_insert(jid, media))
    }

    pub(crate) fn message_media_image(&self, message: &TextMessage) -> Option<Arc<Image>> {
        let media = message.media.as_ref()?;
        let key = message_media_image_key(message);
        Some(self.message_media_images.get_or_insert(&key, media))
    }

    pub(super) fn cache_profile_picture_image(&self, jid: &str) {
        if let Some(media) = self.chat.profile_picture_media(jid) {
            self.profile_picture_images.get_or_insert(jid, media);
        }
    }

    pub(super) fn invalidate_profile_picture_image(&self, jid: &str) {
        self.profile_picture_images.remove(jid);
    }

    pub(super) fn invalidate_message_row(&mut self, chat_jid: &str, message_id: &str) {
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

    pub fn react_to_selected_message(&mut self, emoji: &str) {
        let Some(chat_jid) = self.chat.selected_chat.clone() else {
            return;
        };
        let Some(message) = self.chat.selected_message().cloned() else {
            return;
        };
        if message.status == MessageStatus::Deleted {
            return;
        }

        match self.command_tx.send(RuntimeCommand::ReactToMessage {
            chat_jid,
            message_id: message.id,
            sender: message.sender,
            from_me: message.from_me,
            emoji: emoji.to_string(),
        }) {
            Ok(()) => {
                self.command_status = Some(format!("Reacting {emoji}"));
            }
            Err(error) => {
                self.command_status = Some(format!("Runtime command failed: {error}"));
            }
        }
    }

    pub(super) fn sync_profile_pictures(&mut self) {
        let jids = self
            .chat
            .profile_picture_jids()
            .into_iter()
            .filter(|jid| self.chat.profile_picture_media(jid).is_none())
            .filter(|jid| self.requested_profile_pictures.insert(jid.clone()))
            .collect::<Vec<_>>();
        if jids.is_empty() {
            return;
        }

        for chunk in jids.chunks(PROFILE_PICTURE_SYNC_BATCH_SIZE) {
            if let Err(error) = self.command_tx.send(RuntimeCommand::SyncProfilePictures {
                jids: chunk.to_vec(),
            }) {
                self.command_status =
                    Some(format!("Profile picture sync failed to queue: {error}"));
                break;
            }
        }
    }

    pub(super) fn save_chat_cache(&mut self) {
        if let Err(error) = save_chat_cache(CHAT_CACHE_DB_PATH, &self.chat) {
            self.command_status = Some(format!("Chat cache save failed: {error}"));
        }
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

fn preloaded_profile_picture_images(chat: &ChatStore) -> UiImageCache {
    let cache = UiImageCache::default();
    for (jid, media) in chat.profile_picture_media_entries() {
        cache.get_or_insert(jid, media);
    }
    cache
}

fn message_media_image_key(message: &TextMessage) -> String {
    format!("{}\0{}", message.chat_jid, message.id)
}

impl Focusable for WhatsAppViewer {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

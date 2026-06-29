use std::path::Path;

use crate::memory::trim_process_heap;

use super::{
    chat_store::{ChatStore, PersistentChatStore},
    sqlite::SqliteConnection,
};

pub(super) const CHAT_CACHE_DB_PATH: &str = "whatsapp.db";
const CHAT_CACHE_KEY: &str = "chat_store";

pub(super) fn load_chat_cache(path: impl AsRef<Path>) -> Result<Option<ChatStore>, String> {
    let db = SqliteConnection::open(path.as_ref())?;
    db.ensure_cache_table()?;
    let Some(data) = db.load_cache(CHAT_CACHE_KEY)? else {
        return Ok(None);
    };

    let persistent =
        serde_json::from_slice::<PersistentChatStore>(&data).map_err(|error| error.to_string())?;
    let chat = ChatStore::from_persistent(persistent);
    trim_process_heap();
    Ok(Some(chat))
}

pub(super) fn save_chat_cache(path: impl AsRef<Path>, chat: &ChatStore) -> Result<(), String> {
    let db = SqliteConnection::open(path.as_ref())?;
    db.ensure_cache_table()?;
    let data = serde_json::to_vec(&chat.to_persistent()).map_err(|error| error.to_string())?;
    let result = db.save_cache(CHAT_CACHE_KEY, &data);
    drop(data);
    trim_process_heap();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        chat_title_from_jid, IncomingChat, MessageKind, MessageMedia, MessageMediaFormat,
        MessageStatus, ProfilePictureUpdate, TextMessage,
    };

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
            kind: MessageKind::Text,
            reactions: Vec::new(),
            media: None,
            status: if from_me {
                MessageStatus::Sent
            } else {
                MessageStatus::Received
            },
        }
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
            reactions: Vec::new(),
        });
        store.apply_profile_picture(ProfilePictureUpdate {
            jid: "123@s.whatsapp.net".to_string(),
            url: "https://example.com/avatar.jpg".to_string(),
            media: Some(MessageMedia {
                format: MessageMediaFormat::Jpeg,
                bytes: vec![0xff, 0xd8, 0xff, 0xdb],
            }),
        });
        store.select_chat("123@s.whatsapp.net".to_string());

        super::save_chat_cache(&path, &store).unwrap();
        let mut loaded = super::load_chat_cache(&path).unwrap().unwrap();
        let _ = std::fs::remove_file(path);

        assert_eq!(loaded.chats.len(), 1);
        assert_eq!(loaded.messages.len(), 1);
        assert_eq!(loaded.selected_chat.as_deref(), Some("123@s.whatsapp.net"));
        assert_eq!(loaded.selected_message_count(), 1);
        assert_eq!(
            loaded.profile_picture_url("123@s.whatsapp.net"),
            Some("https://example.com/avatar.jpg")
        );
        assert_eq!(
            loaded.profile_picture_media("123@s.whatsapp.net"),
            Some(&MessageMedia {
                format: MessageMediaFormat::Jpeg,
                bytes: vec![0xff, 0xd8, 0xff, 0xdb],
            })
        );
        assert!(!loaded.merge_text_message(cached_message));
        assert_eq!(loaded.messages.len(), 1);
    }
}

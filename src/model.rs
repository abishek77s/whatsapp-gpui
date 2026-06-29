use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct ChatSummary {
    pub jid: String,
    pub title: String,
    pub is_group: bool,
    pub last_message: Option<String>,
    pub last_timestamp: i64,
    pub unread_count: u32,
    pub participant_count: Option<usize>,
}

impl ChatSummary {
    pub fn new(jid: impl Into<String>, title: impl Into<String>, is_group: bool) -> Self {
        Self {
            jid: jid.into(),
            title: title.into(),
            is_group,
            last_message: None,
            last_timestamp: 0,
            unread_count: 0,
            participant_count: None,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub enum MessageStatus {
    Received,
    Sent,
    Sending,
    Failed(String),
    Edited,
    Deleted,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub enum MessageKind {
    #[default]
    Text,
    Image,
    Video,
    Sticker,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct TextMessage {
    pub id: String,
    pub chat_jid: String,
    pub sender: String,
    pub sender_display_name: String,
    pub from_me: bool,
    pub timestamp: i64,
    pub text: String,
    #[serde(default)]
    pub kind: MessageKind,
    #[serde(default)]
    pub reactions: Vec<String>,
    #[serde(default, skip_serializing)]
    pub media: Option<MessageMedia>,
    pub status: MessageStatus,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct MessageMedia {
    pub format: MessageMediaFormat,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub enum MessageMediaFormat {
    Png,
    Jpeg,
    Webp,
    Gif,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct IncomingChat {
    pub jid: String,
    pub title: Option<String>,
    pub is_group: bool,
    pub unread_count: u32,
    pub messages: Vec<TextMessage>,
    #[serde(default)]
    pub reactions: Vec<MessageReaction>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct MessageReaction {
    pub chat_jid: String,
    pub message_id: String,
    pub emoji: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct ProfilePictureUpdate {
    pub jid: String,
    pub url: String,
    pub media: Option<MessageMedia>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct GroupChatMetadata {
    pub jid: String,
    pub title: String,
    pub participant_count: usize,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct ContactNameUpdate {
    pub jids: Vec<String>,
    pub name: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct QuotedMessage {
    pub id: String,
    pub sender: String,
    pub sender_display_name: String,
    pub text: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub enum ComposeMode {
    #[default]
    New,
    Reply(QuotedMessage),
    Edit {
        message_id: String,
    },
}

pub fn is_group_jid(jid: &str) -> bool {
    jid.ends_with("@g.us")
}

pub fn chat_title_from_jid(jid: &str) -> String {
    let user = jid.split('@').next().unwrap_or(jid).trim();
    if user.is_empty() {
        jid.to_string()
    } else {
        user.to_string()
    }
}

pub fn sender_display_name(sender_jid: &str, push_name: Option<&str>, from_me: bool) -> String {
    if from_me {
        return "Me".to_string();
    }

    push_name
        .and_then(non_empty_trimmed)
        .unwrap_or_else(|| chat_title_from_jid(sender_jid))
}

fn non_empty_trimmed(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sender_display_name_prefers_push_name() {
        assert_eq!(
            sender_display_name("123@s.whatsapp.net", Some(" Ada "), false),
            "Ada"
        );
    }

    #[test]
    fn sender_display_name_falls_back_to_jid_user() {
        assert_eq!(
            sender_display_name("123@s.whatsapp.net", Some(" "), false),
            "123"
        );
    }

    #[test]
    fn sender_display_name_labels_self_messages() {
        assert_eq!(
            sender_display_name("123@s.whatsapp.net", Some("Ada"), true),
            "Me"
        );
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MessageStatus {
    Received,
    Sent,
    Sending,
    Failed(String),
    Edited,
    Deleted,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextMessage {
    pub id: String,
    pub chat_jid: String,
    pub sender: String,
    pub from_me: bool,
    pub timestamp: i64,
    pub text: String,
    pub status: MessageStatus,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IncomingChat {
    pub jid: String,
    pub title: Option<String>,
    pub is_group: bool,
    pub unread_count: u32,
    pub messages: Vec<TextMessage>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupChatMetadata {
    pub jid: String,
    pub title: String,
    pub participant_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuotedMessage {
    pub id: String,
    pub sender: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ComposeMode {
    New,
    Reply(QuotedMessage),
    Edit { message_id: String },
}

impl Default for ComposeMode {
    fn default() -> Self {
        Self::New
    }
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

use std::{
    str::FromStr,
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context as _, Result};
use wa_rs::{wa_rs_proto::whatsapp as wa, Jid};

use crate::model::QuotedMessage;

pub(super) fn text_message(text: &str) -> wa::Message {
    wa::Message {
        conversation: Some(text.to_string()),
        ..Default::default()
    }
}

pub(super) fn reply_message(chat_jid: &str, quoted: &QuotedMessage, text: &str) -> wa::Message {
    wa::Message {
        extended_text_message: Some(Box::new(wa::message::ExtendedTextMessage {
            text: Some(text.to_string()),
            context_info: Some(Box::new(wa::ContextInfo {
                stanza_id: Some(quoted.id.clone()),
                participant: Some(quoted.sender.clone()),
                quoted_message: Some(Box::new(wa::Message {
                    conversation: Some(quoted.text.clone()),
                    ..Default::default()
                })),
                remote_jid: Some(chat_jid.to_string()),
                ..Default::default()
            })),
            ..Default::default()
        })),
        ..Default::default()
    }
}

pub(super) fn parse_jid(jid: &str) -> Result<Jid> {
    Jid::from_str(jid).with_context(|| format!("Invalid chat JID: {jid}"))
}

pub(super) fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

use wa_rs::{
    proto_helpers::MessageExt, types::events::LazyConversation, wa_rs_proto::whatsapp as wa, Client,
};

use crate::model::{
    chat_title_from_jid, is_group_jid, sender_display_name, IncomingChat, MessageKind,
    MessageMedia, MessageMediaFormat, MessageReaction, MessageStatus, TextMessage,
};

pub(super) async fn history_chat_from_lazy(
    lazy: LazyConversation,
    client: &Client,
) -> Option<IncomingChat> {
    let conversation = lazy.get()?;
    let jid = conversation.id.clone();
    let is_group = is_group_jid(&jid);
    let mut messages = Vec::new();
    let mut reactions = Vec::new();
    for history_message in &conversation.messages {
        let Some(web_message) = history_message.message.as_ref() else {
            continue;
        };
        if let Some(reaction) = reaction_from_web_message(&jid, web_message) {
            reactions.push(reaction);
        } else if let Some(mut message) = text_message_from_web_message(&jid, web_message) {
            if matches!(message.kind, MessageKind::Sticker) && message.media.is_none() {
                if let Some(proto_message) = web_message.message.as_ref() {
                    message.media = downloadable_sticker_media(client, proto_message).await;
                }
            }
            messages.push(message);
        }
    }

    Some(IncomingChat {
        jid: jid.clone(),
        title: history_chat_title(
            is_group,
            conversation.display_name.as_deref(),
            conversation.name.as_deref(),
            &jid,
        ),
        is_group,
        unread_count: conversation.unread_count.unwrap_or(0),
        messages,
        reactions,
    })
}

fn history_chat_title(
    is_group: bool,
    display_name: Option<&str>,
    name: Option<&str>,
    jid: &str,
) -> Option<String> {
    let primary = if is_group { name } else { display_name };
    let secondary = if is_group { display_name } else { name };

    primary
        .and_then(non_empty_trimmed)
        .or_else(|| secondary.and_then(non_empty_trimmed))
        .or_else(|| Some(chat_title_from_jid(jid)))
}

fn text_message_from_web_message(
    fallback_chat_jid: &str,
    web_message: &wa::WebMessageInfo,
) -> Option<TextMessage> {
    let message = web_message.message.as_ref()?;
    let (kind, text) = display_content(message)?;
    let id = web_message.key.id.clone()?;
    let chat_jid = web_message
        .key
        .remote_jid
        .clone()
        .filter(|jid| !jid.is_empty())
        .unwrap_or_else(|| fallback_chat_jid.to_string());
    let from_me = web_message.key.from_me.unwrap_or(false);
    let sender = if from_me {
        "me".to_string()
    } else {
        web_message
            .key
            .participant
            .clone()
            .or_else(|| web_message.participant.clone())
            .unwrap_or_else(|| chat_jid.clone())
    };
    let sender_display_name =
        sender_display_name(&sender, web_message.push_name.as_deref(), from_me);

    Some(TextMessage {
        id,
        chat_jid,
        sender,
        sender_display_name,
        from_me,
        timestamp: web_message.message_timestamp.unwrap_or(0) as i64,
        text,
        kind,
        reactions: Vec::new(),
        media: message_media(message),
        status: if from_me {
            MessageStatus::Sent
        } else {
            MessageStatus::Received
        },
    })
}

pub(super) fn reaction_from_message(
    fallback_chat_jid: &str,
    _message_id: &str,
    message: &wa::Message,
) -> Option<MessageReaction> {
    let base = message.get_base_message();
    let reaction = base.reaction_message.as_ref()?;
    let target = reaction.key.as_ref()?;
    let target_id = target.id.as_deref().filter(|id| !id.is_empty())?;
    let chat_jid = target
        .remote_jid
        .clone()
        .filter(|jid| !jid.is_empty())
        .unwrap_or_else(|| fallback_chat_jid.to_string());
    let emoji = reaction.text.clone().unwrap_or_default();

    Some(MessageReaction {
        chat_jid,
        message_id: target_id.to_string(),
        emoji,
    })
}

fn reaction_from_web_message(
    fallback_chat_jid: &str,
    web_message: &wa::WebMessageInfo,
) -> Option<MessageReaction> {
    let message = web_message.message.as_ref()?;
    let message_id = web_message.key.id.as_deref().unwrap_or_default();
    reaction_from_message(fallback_chat_jid, message_id, message)
}

pub(super) fn display_content(message: &wa::Message) -> Option<(MessageKind, String)> {
    if let Some(text) = message.text_content().filter(|text| !text.is_empty()) {
        return Some((MessageKind::Text, text.to_string()));
    }

    let base = message.get_base_message();
    if base.image_message.is_some() {
        return Some((MessageKind::Image, "image received".to_string()));
    }
    if base.video_message.is_some() || base.ptv_message.is_some() {
        return Some((MessageKind::Video, "video received".to_string()));
    }
    if base.sticker_message.is_some() {
        return Some((MessageKind::Sticker, "sticker received".to_string()));
    }

    None
}

pub(super) fn message_media(message: &wa::Message) -> Option<MessageMedia> {
    let base = message.get_base_message();
    let sticker = base.sticker_message.as_ref()?;
    sticker.png_thumbnail.as_ref().map(|bytes| MessageMedia {
        format: MessageMediaFormat::Png,
        bytes: bytes.clone(),
    })
}

pub(super) async fn downloadable_sticker_media(
    client: &Client,
    message: &wa::Message,
) -> Option<MessageMedia> {
    if let Some(media) = message_media(message) {
        return Some(media);
    }

    let sticker = message.get_base_message().sticker_message.as_ref()?;
    match client.download(sticker.as_ref()).await {
        Ok(bytes) => Some(MessageMedia {
            format: media_format_from_mime(sticker.mimetype.as_deref())
                .unwrap_or(MessageMediaFormat::Webp),
            bytes,
        }),
        Err(error) => {
            log::debug!("failed to download sticker media: {error:#}");
            None
        }
    }
}

fn media_format_from_mime(mime: Option<&str>) -> Option<MessageMediaFormat> {
    match mime {
        Some("image/png") => Some(MessageMediaFormat::Png),
        Some("image/jpeg") | Some("image/jpg") => Some(MessageMediaFormat::Jpeg),
        Some("image/webp") => Some(MessageMediaFormat::Webp),
        Some("image/gif") => Some(MessageMediaFormat::Gif),
        _ => None,
    }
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
    fn direct_history_title_prefers_display_name() {
        assert_eq!(
            history_chat_title(
                false,
                Some(" Ada Lovelace "),
                Some("Profile Tag"),
                "123@s.whatsapp.net"
            ),
            Some("Ada Lovelace".to_string())
        );
    }

    #[test]
    fn group_history_title_keeps_group_name_first() {
        assert_eq!(
            history_chat_title(
                true,
                Some("Participant Display"),
                Some("Group Subject"),
                "1203630@g.us"
            ),
            Some("Group Subject".to_string())
        );
    }
}

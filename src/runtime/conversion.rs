use wa_rs::{
    proto_helpers::MessageExt, types::events::LazyConversation, wa_rs_proto::whatsapp as wa,
};

use crate::model::{
    chat_title_from_jid, is_group_jid, sender_display_name, IncomingChat, MessageStatus,
    TextMessage,
};

pub(super) fn history_chat_from_lazy(lazy: LazyConversation) -> Option<IncomingChat> {
    let conversation = lazy.get()?;
    let jid = conversation.id.clone();
    let is_group = is_group_jid(&jid);
    let messages = conversation
        .messages
        .iter()
        .filter_map(|history_message| {
            let web_message = history_message.message.as_ref()?;
            text_message_from_web_message(&jid, web_message)
        })
        .collect();

    Some(IncomingChat {
        jid: jid.clone(),
        title: conversation
            .name
            .clone()
            .filter(|title| !title.trim().is_empty())
            .or_else(|| Some(chat_title_from_jid(&jid))),
        is_group,
        unread_count: conversation.unread_count.unwrap_or(0),
        messages,
    })
}

fn text_message_from_web_message(
    fallback_chat_jid: &str,
    web_message: &wa::WebMessageInfo,
) -> Option<TextMessage> {
    let message = web_message.message.as_ref()?;
    let text = message.text_content().filter(|text| !text.is_empty())?;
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
        text: text.to_string(),
        status: if from_me {
            MessageStatus::Sent
        } else {
            MessageStatus::Received
        },
    })
}

use std::sync::{mpsc::Sender, Arc};

use wa_rs::{
    types::{
        events::Event,
        message::{EditAttribute, MessageSource},
    },
    Client,
};

use crate::model::{sender_display_name, GroupChatMetadata, MessageStatus, TextMessage};

use super::{
    contact_names::{contact_name_update_from_event, debug_jids, CONTACT_LOG_TARGET},
    conversion::{
        display_content, downloadable_sticker_media, history_chat_from_lazy, reaction_from_message,
    },
    AppEvent,
};

pub(super) async fn dispatch_event(event: Event, client: Arc<Client>, sender: &Sender<AppEvent>) {
    match event {
        Event::PairingQrCode { code, timeout } => {
            let _ = sender.send(AppEvent::Qr {
                code,
                timeout_secs: timeout.as_secs(),
            });
        }
        Event::Connected(_) => {
            let _ = sender.send(AppEvent::Connected);
            dispatch_group_metadata(client, sender).await;
        }
        Event::LoggedOut(logged_out) => {
            let _ = sender.send(AppEvent::LoggedOut {
                reason: format!("{:?}", logged_out.reason),
            });
        }
        Event::PairError(error) => {
            send_error(sender, format!("Pairing failed: {}", error.error));
        }
        Event::ConnectFailure(failure) => {
            send_error(
                sender,
                format!(
                    "Connection failed: {:?}: {}",
                    failure.reason, failure.message
                ),
            );
        }
        Event::Disconnected(_) => {
            send_error(sender, "Disconnected from WhatsApp".to_string());
        }
        Event::StreamError(error) => {
            send_error(sender, format!("WhatsApp stream error: {}", error.code));
        }
        Event::ClientOutdated(_) => {
            send_error(sender, "WhatsApp client version is outdated".to_string());
        }
        Event::TemporaryBan(ban) => {
            send_error(sender, format!("Temporary ban: {:?}", ban.code));
        }
        Event::JoinedGroup(lazy) => {
            if let Some(chat) = history_chat_from_lazy(lazy, &client).await {
                let _ = sender.send(AppEvent::HistoryChat(chat));
            }
        }
        Event::Message(message, info) => {
            let chat_jid = preferred_chat_jid(&client, &info.source).await;
            let message_id = info.id.to_string();

            if matches!(
                info.edit,
                EditAttribute::SenderRevoke | EditAttribute::AdminRevoke
            ) {
                let target_id = info
                    .meta_info
                    .target_id
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or(message_id);
                let _ = sender.send(AppEvent::MessageDeleted {
                    chat_jid,
                    message_id: target_id,
                });
                return;
            }

            if let Some(reaction) = reaction_from_message(&chat_jid, &message_id, &message) {
                let _ = sender.send(AppEvent::MessageReaction(reaction));
                return;
            }

            let Some((kind, text)) = display_content(&message) else {
                return;
            };

            if info.edit == EditAttribute::MessageEdit {
                let _ = sender.send(AppEvent::MessageEdited {
                    chat_jid,
                    message_id,
                    text,
                });
                return;
            }

            let sender_jid = preferred_sender_jid(&client, &info.source).await;
            let from_me = info.source.is_from_me;
            let sender_display_name =
                sender_display_name(&sender_jid, Some(&info.push_name), from_me);
            let media = downloadable_sticker_media(&client, &message).await;

            let _ = sender.send(AppEvent::TextMessage(TextMessage {
                id: message_id,
                chat_jid,
                sender: sender_jid,
                sender_display_name,
                from_me,
                timestamp: info.timestamp.timestamp(),
                text,
                kind,
                reactions: Vec::new(),
                media,
                status: if from_me {
                    MessageStatus::Sent
                } else {
                    MessageStatus::Received
                },
            }));
        }
        Event::ContactUpdate(update) => {
            log::debug!(
                target: CONTACT_LOG_TARGET,
                "received wa-rs ContactUpdate full_sync={} full_name_present={} first_name_present={} pn_present={} lid_present={}",
                update.from_full_sync,
                update.action.full_name.as_deref().is_some_and(|value| !value.trim().is_empty()),
                update.action.first_name.as_deref().is_some_and(|value| !value.trim().is_empty()),
                update.action.pn_jid.as_deref().is_some_and(|value| !value.trim().is_empty()),
                update.action.lid_jid.as_deref().is_some_and(|value| !value.trim().is_empty()),
            );
            if let Some(contact_name) = contact_name_update_from_event(update) {
                log::debug!(
                    target: CONTACT_LOG_TARGET,
                    "emitting contact name update from live event name_chars={} jids={}",
                    contact_name.name.chars().count(),
                    debug_jids(&contact_name.jids),
                );
                let _ = sender.send(AppEvent::ContactName(contact_name));
            } else {
                log::debug!(
                    target: CONTACT_LOG_TARGET,
                    "ignored live ContactUpdate because it had no usable saved name or JID",
                );
            }
        }
        _ => {}
    }
}

async fn preferred_chat_jid(client: &Client, source: &MessageSource) -> String {
    if source.is_group {
        return source.chat.to_string();
    }

    let chat_jid = source.chat.to_string();
    let alternate_jid = source.sender_alt.as_ref().map(ToString::to_string);
    preferred_phone_jid(client, &chat_jid, alternate_jid.as_deref()).await
}

async fn preferred_sender_jid(client: &Client, source: &MessageSource) -> String {
    let sender_jid = source.sender.to_string();
    let alternate_jid = source.sender_alt.as_ref().map(ToString::to_string);
    preferred_phone_jid(client, &sender_jid, alternate_jid.as_deref()).await
}

async fn preferred_phone_jid(client: &Client, jid: &str, alternate_jid: Option<&str>) -> String {
    if is_phone_jid(jid) {
        return jid.to_string();
    }

    if let Some(alternate_jid) = alternate_jid.filter(|jid| is_phone_jid(jid)) {
        return alternate_jid.to_string();
    }

    if is_lid_jid(jid) {
        if let Some(phone) = client.get_phone_number_from_lid(jid).await {
            return phone_jid(&phone);
        }
    }

    jid.to_string()
}

fn is_phone_jid(jid: &str) -> bool {
    jid.ends_with("@s.whatsapp.net")
}

fn is_lid_jid(jid: &str) -> bool {
    jid.ends_with("@lid")
}

fn phone_jid(phone: &str) -> String {
    if phone.contains('@') {
        phone.to_string()
    } else {
        format!("{phone}@s.whatsapp.net")
    }
}

async fn dispatch_group_metadata(client: Arc<Client>, sender: &Sender<AppEvent>) {
    match client.groups().get_participating().await {
        Ok(groups) => {
            let groups = groups
                .into_values()
                .map(|group| GroupChatMetadata {
                    jid: group.id.to_string(),
                    title: group.subject,
                    participant_count: group.participants.len(),
                })
                .collect::<Vec<_>>();
            let _ = sender.send(AppEvent::GroupMetadata { groups });
        }
        Err(error) => {
            log::warn!("Failed to fetch group metadata: {error:#}");
        }
    }
}

pub(super) fn send_error(sender: &Sender<AppEvent>, message: String) {
    let _ = sender.send(AppEvent::Error { message });
}

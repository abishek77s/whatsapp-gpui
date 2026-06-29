use std::{
    sync::{mpsc::Sender, Arc},
    time::Duration,
};

use anyhow::{Context as _, Result};
use tokio::sync::mpsc::UnboundedReceiver;
use wa_rs::{http::HttpRequest, traits::Backend, wa_rs_proto::whatsapp as wa, Client, RevokeType};

use crate::model::{
    is_group_jid, MessageKind, MessageMedia, MessageMediaFormat, MessageReaction, MessageStatus,
    ProfilePictureUpdate, QuotedMessage, TextMessage,
};

use super::{
    contact_sync::sync_contact_names,
    message_builders::{now_unix_secs, parse_jid, reply_message, text_message},
    AppEvent, RuntimeCommand,
};

pub(super) async fn command_loop(
    client: Arc<Client>,
    backend: Arc<dyn Backend>,
    mut command_rx: UnboundedReceiver<RuntimeCommand>,
    sender: Sender<AppEvent>,
) {
    while let Some(command) = command_rx.recv().await {
        if let Err(error) = process_command(&client, backend.clone(), command, &sender).await {
            let _ = sender.send(AppEvent::CommandFailed {
                action: "Command".to_string(),
                message: format!("{error:#}"),
            });
        }
    }
}

async fn process_command(
    client: &Client,
    backend: Arc<dyn Backend>,
    command: RuntimeCommand,
    sender: &Sender<AppEvent>,
) -> Result<()> {
    match command {
        RuntimeCommand::SendText { chat_jid, text } => {
            send_outbound_text(client, sender, chat_jid, text, None).await?;
        }
        RuntimeCommand::ReplyText {
            chat_jid,
            quoted_message,
            text,
        } => {
            send_outbound_text(client, sender, chat_jid, text, Some(quoted_message)).await?;
        }
        RuntimeCommand::EditText {
            chat_jid,
            message_id,
            text,
        } => {
            client
                .wait_for_connected(Duration::from_secs(30))
                .await
                .context("WhatsApp is not connected")?;
            let jid = parse_jid(&chat_jid)?;
            client
                .edit_message(jid, message_id.clone(), text_message(&text))
                .await?;
            let _ = sender.send(AppEvent::MessageEdited {
                chat_jid,
                message_id,
                text,
            });
        }
        RuntimeCommand::DeleteMessage {
            chat_jid,
            message_id,
        } => {
            client
                .wait_for_connected(Duration::from_secs(30))
                .await
                .context("WhatsApp is not connected")?;
            let jid = parse_jid(&chat_jid)?;
            client
                .revoke_message(jid, message_id.clone(), RevokeType::Sender)
                .await?;
            let _ = sender.send(AppEvent::MessageDeleted {
                chat_jid,
                message_id,
            });
        }
        RuntimeCommand::ReactToMessage {
            chat_jid,
            message_id,
            sender: target_sender,
            from_me,
            emoji,
        } => {
            client
                .wait_for_connected(Duration::from_secs(30))
                .await
                .context("WhatsApp is not connected")?;
            let jid = parse_jid(&chat_jid)?;
            let reaction = wa::message::ReactionMessage {
                key: Some(wa::MessageKey {
                    remote_jid: Some(chat_jid.clone()),
                    id: Some(message_id.clone()),
                    from_me: Some(from_me),
                    participant: if is_group_jid(&chat_jid) && !target_sender.trim().is_empty() {
                        Some(target_sender)
                    } else {
                        None
                    },
                }),
                text: Some(emoji.clone()),
                sender_timestamp_ms: Some(now_unix_secs().saturating_mul(1000)),
                ..Default::default()
            };
            client
                .send_message(
                    jid,
                    wa::Message {
                        reaction_message: Some(reaction),
                        ..Default::default()
                    },
                )
                .await?;
            let _ = sender.send(AppEvent::MessageReaction(MessageReaction {
                chat_jid,
                message_id,
                emoji,
            }));
        }
        RuntimeCommand::SyncContactNames => {
            let (names, collections) = sync_contact_names(client, backend, sender).await?;
            let _ = sender.send(AppEvent::ContactNameSyncFinished { names, collections });
        }
        RuntimeCommand::SyncProfilePictures { jids } => {
            sync_profile_pictures(client, sender, jids).await?;
        }
    }

    Ok(())
}

async fn sync_profile_pictures(
    client: &Client,
    sender: &Sender<AppEvent>,
    jids: Vec<String>,
) -> Result<()> {
    client
        .wait_for_connected(Duration::from_secs(30))
        .await
        .context("WhatsApp is not connected")?;

    for jid in jids {
        let Ok(parsed_jid) = parse_jid(&jid) else {
            continue;
        };
        match client
            .contacts()
            .get_profile_picture(&parsed_jid, true)
            .await
        {
            Ok(Some(profile_picture)) if !profile_picture.url.trim().is_empty() => {
                let media = fetch_profile_picture_media(client, &profile_picture.url).await;
                let _ = sender.send(AppEvent::ProfilePicture(ProfilePictureUpdate {
                    jid,
                    url: profile_picture.url,
                    media,
                }));
            }
            Ok(_) => {}
            Err(error) => {
                log::debug!("profile picture lookup failed for {jid}: {error:#}");
            }
        }
    }

    Ok(())
}

async fn fetch_profile_picture_media(client: &Client, url: &str) -> Option<MessageMedia> {
    match client.http_client.execute(HttpRequest::get(url)).await {
        Ok(response) if response.status_code < 300 => {
            let format = media_format_from_bytes(&response.body)?;
            Some(MessageMedia {
                format,
                bytes: response.body,
            })
        }
        Ok(response) => {
            log::debug!(
                "profile picture fetch failed with status {}",
                response.status_code
            );
            None
        }
        Err(error) => {
            log::debug!("profile picture fetch failed: {error:#}");
            None
        }
    }
}

fn media_format_from_bytes(bytes: &[u8]) -> Option<MessageMediaFormat> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some(MessageMediaFormat::Png)
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some(MessageMediaFormat::Jpeg)
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(MessageMediaFormat::Webp)
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(MessageMediaFormat::Gif)
    } else {
        None
    }
}

async fn send_outbound_text(
    client: &Client,
    sender: &Sender<AppEvent>,
    chat_jid: String,
    text: String,
    quoted_message: Option<QuotedMessage>,
) -> Result<()> {
    let jid = parse_jid(&chat_jid)?;
    let local_id = format!("local-{}", client.generate_message_id().await);
    let sender_jid = client
        .get_pn()
        .await
        .map(|jid| jid.to_string())
        .unwrap_or_else(|| "me".to_string());

    let _ = sender.send(AppEvent::TextMessage(TextMessage {
        id: local_id.clone(),
        chat_jid: chat_jid.clone(),
        sender: sender_jid,
        sender_display_name: "Me".to_string(),
        from_me: true,
        timestamp: now_unix_secs(),
        text: text.clone(),
        kind: MessageKind::Text,
        reactions: Vec::new(),
        media: None,
        status: MessageStatus::Sending,
    }));

    let send_result = async {
        client
            .wait_for_connected(Duration::from_secs(30))
            .await
            .context("WhatsApp is not connected")?;

        match quoted_message {
            Some(quoted_message) => {
                client
                    .send_message(jid, reply_message(&chat_jid, &quoted_message, &text))
                    .await
            }
            None => client.send_message(jid, text_message(&text)).await,
        }
    }
    .await;

    match send_result {
        Ok(message_id) => {
            let _ = sender.send(AppEvent::MessageSent {
                chat_jid,
                local_id,
                message_id,
                sender: client.get_pn().await.map(|jid| jid.to_string()),
            });
        }
        Err(error) => {
            let _ = sender.send(AppEvent::MessageSendFailed {
                chat_jid,
                local_id,
                message: format!("{error:#}"),
            });
        }
    }

    Ok(())
}

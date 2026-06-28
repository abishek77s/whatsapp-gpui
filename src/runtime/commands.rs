use std::{
    sync::{mpsc::Sender, Arc},
    time::Duration,
};

use anyhow::{Context as _, Result};
use tokio::sync::mpsc::UnboundedReceiver;
use wa_rs::{traits::Backend, Client, RevokeType};

use crate::model::{MessageKind, MessageStatus, QuotedMessage, TextMessage};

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
        RuntimeCommand::SyncContactNames => {
            let (names, collections) = sync_contact_names(client, backend, sender).await?;
            let _ = sender.send(AppEvent::ContactNameSyncFinished { names, collections });
        }
    }

    Ok(())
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

use std::{
    path::PathBuf,
    str::FromStr,
    sync::{mpsc::Sender, Arc},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context as _, Result};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use wa_rs::{
    bot::Bot,
    proto_helpers::MessageExt,
    store::SqliteStore,
    transport::{TokioWebSocketTransportFactory, UreqHttpClient},
    types::{
        events::{Event, LazyConversation},
        message::EditAttribute,
    },
    wa_rs_proto::whatsapp as wa,
    Client, Jid, RevokeType,
};

use crate::model::{
    chat_title_from_jid, is_group_jid, sender_display_name, GroupChatMetadata, IncomingChat,
    MessageStatus, QuotedMessage, TextMessage,
};

pub type RuntimeCommandSender = UnboundedSender<RuntimeCommand>;

#[derive(Clone, Debug)]
pub enum RuntimeCommand {
    SendText {
        chat_jid: String,
        text: String,
    },
    ReplyText {
        chat_jid: String,
        quoted_message: QuotedMessage,
        text: String,
    },
    EditText {
        chat_jid: String,
        message_id: String,
        text: String,
    },
    DeleteMessage {
        chat_jid: String,
        message_id: String,
    },
}

#[derive(Clone, Debug)]
pub enum AppEvent {
    Qr {
        code: String,
        timeout_secs: u64,
    },
    Connected,
    LoggedOut {
        reason: String,
    },
    Error {
        message: String,
    },
    HistoryChat(IncomingChat),
    TextMessage(TextMessage),
    GroupMetadata {
        groups: Vec<GroupChatMetadata>,
    },
    MessageEdited {
        chat_jid: String,
        message_id: String,
        text: String,
    },
    MessageSent {
        chat_jid: String,
        local_id: String,
        message_id: String,
        sender: Option<String>,
    },
    MessageSendFailed {
        chat_jid: String,
        local_id: String,
        message: String,
    },
    MessageDeleted {
        chat_jid: String,
        message_id: String,
    },
    CommandFailed {
        action: String,
        message: String,
    },
}

#[derive(Clone, Debug)]
pub struct RuntimeConfig {
    pub db_path: PathBuf,
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        Self {
            db_path: PathBuf::from("whatsapp.db"),
        }
    }
}

pub fn spawn_runtime(config: RuntimeConfig, sender: Sender<AppEvent>) -> RuntimeCommandSender {
    let (command_tx, command_rx) = mpsc::unbounded_channel();

    thread::spawn(move || {
        let runtime = match tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
        {
            Ok(runtime) => runtime,
            Err(error) => {
                send_error(&sender, format!("Failed to start Tokio runtime: {error}"));
                return;
            }
        };

        if let Err(error) = runtime.block_on(run_runtime(config, sender.clone(), command_rx)) {
            send_error(&sender, format!("{error:#}"));
        }
    });

    command_tx
}

pub async fn run_runtime(
    config: RuntimeConfig,
    sender: Sender<AppEvent>,
    command_rx: UnboundedReceiver<RuntimeCommand>,
) -> Result<()> {
    let db_path = config.db_path.to_string_lossy().to_string();
    let backend = Arc::new(
        SqliteStore::new(&db_path)
            .await
            .with_context(|| format!("Failed to open SQLite session store at {db_path}"))?,
    );

    let event_sender = sender.clone();
    let mut bot = Bot::builder()
        .with_backend(backend)
        .with_transport_factory(TokioWebSocketTransportFactory::new())
        .with_http_client(UreqHttpClient::new())
        .on_event(move |event, client| {
            let event_sender = event_sender.clone();
            async move {
                dispatch_event(event, client, &event_sender).await;
            }
        })
        .build()
        .await
        .context("Failed to build WhatsApp bot")?;

    let client = bot.client();
    tokio::spawn(command_loop(client, command_rx, sender.clone()));

    let handle = bot.run().await.context("Failed to start WhatsApp bot")?;
    handle.await.context("WhatsApp runtime task panicked")?;
    Ok(())
}

async fn command_loop(
    client: Arc<Client>,
    mut command_rx: UnboundedReceiver<RuntimeCommand>,
    sender: Sender<AppEvent>,
) {
    while let Some(command) = command_rx.recv().await {
        if let Err(error) = process_command(&client, command, &sender).await {
            let _ = sender.send(AppEvent::CommandFailed {
                action: "Command".to_string(),
                message: format!("{error:#}"),
            });
        }
    }
}

async fn process_command(
    client: &Client,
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

async fn dispatch_event(event: Event, client: Arc<Client>, sender: &Sender<AppEvent>) {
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
            if let Some(chat) = history_chat_from_lazy(lazy) {
                let _ = sender.send(AppEvent::HistoryChat(chat));
            }
        }
        Event::Message(message, info) => {
            let chat_jid = info.source.chat.to_string();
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

            let Some(text) = message.text_content().filter(|text| !text.is_empty()) else {
                return;
            };

            if info.edit == EditAttribute::MessageEdit {
                let _ = sender.send(AppEvent::MessageEdited {
                    chat_jid,
                    message_id,
                    text: text.to_string(),
                });
                return;
            }

            let sender_jid = info.source.sender.to_string();
            let from_me = info.source.is_from_me;
            let sender_display_name =
                sender_display_name(&sender_jid, Some(&info.push_name), from_me);

            let _ = sender.send(AppEvent::TextMessage(TextMessage {
                id: message_id,
                chat_jid,
                sender: sender_jid,
                sender_display_name,
                from_me,
                timestamp: info.timestamp.timestamp(),
                text: text.to_string(),
                status: if from_me {
                    MessageStatus::Sent
                } else {
                    MessageStatus::Received
                },
            }));
        }
        _ => {}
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

fn history_chat_from_lazy(lazy: LazyConversation) -> Option<IncomingChat> {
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

fn text_message(text: &str) -> wa::Message {
    wa::Message {
        conversation: Some(text.to_string()),
        ..Default::default()
    }
}

fn reply_message(chat_jid: &str, quoted: &QuotedMessage, text: &str) -> wa::Message {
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

fn parse_jid(jid: &str) -> Result<Jid> {
    Jid::from_str(jid).with_context(|| format!("Invalid chat JID: {jid}"))
}

fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

fn send_error(sender: &Sender<AppEvent>, message: String) {
    let _ = sender.send(AppEvent::Error { message });
}

mod commands;
mod contact_names;
mod contact_sync;
mod conversion;
mod events;
mod message_builders;

use std::{
    path::PathBuf,
    sync::{mpsc::Sender, Arc},
    thread,
};

use anyhow::{Context as _, Result};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use wa_rs::{
    bot::Bot,
    store::SqliteStore,
    transport::{TokioWebSocketTransportFactory, UreqHttpClient},
};

use crate::model::{
    ContactNameUpdate, GroupChatMetadata, IncomingChat, MessageReaction, ProfilePictureUpdate,
    QuotedMessage, TextMessage,
};

use self::{
    commands::command_loop,
    events::{dispatch_event, send_error},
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
    ReactToMessage {
        chat_jid: String,
        message_id: String,
        sender: String,
        from_me: bool,
        emoji: String,
    },
    SyncContactNames,
    SyncProfilePictures {
        jids: Vec<String>,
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
    MessageReaction(MessageReaction),
    ProfilePicture(ProfilePictureUpdate),
    GroupMetadata {
        groups: Vec<GroupChatMetadata>,
    },
    ContactName(ContactNameUpdate),
    ContactNameSyncFinished {
        names: usize,
        collections: usize,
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
        let runtime = match tokio::runtime::Builder::new_current_thread()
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
    let command_backend: Arc<dyn wa_rs::traits::Backend> = backend.clone();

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
    tokio::spawn(command_loop(
        client,
        command_backend,
        command_rx,
        sender.clone(),
    ));

    let handle = bot.run().await.context("Failed to start WhatsApp bot")?;
    handle.await.context("WhatsApp runtime task panicked")?;
    Ok(())
}

use std::{
    io::{self, Write},
    sync::mpsc,
};

use anyhow::Result;
use whatsapp_text_viewer::{
    qr,
    runtime::{self, AppEvent, RuntimeCommand, RuntimeConfig},
    tune_process_memory,
};

fn main() -> Result<()> {
    tune_process_memory();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();

    let (events_tx, events_rx) = mpsc::channel();
    let commands = runtime::spawn_runtime(RuntimeConfig::default(), events_tx);
    let mut contact_name_sync_requested = false;

    println!("WhatsApp text viewer");
    println!("Session store: whatsapp.db");

    while let Ok(event) = events_rx.recv() {
        match event {
            AppEvent::Qr { code, timeout_secs } => {
                println!();
                println!("QR code valid for {timeout_secs} seconds");
                match qr::render_qr(&code) {
                    Ok(rendered) => println!("{rendered}"),
                    Err(error) => println!("QR render failed: {error}"),
                }
                println!("Payload:");
                println!("{code}");
                println!("Waiting for scan...");
                let _ = io::stdout().flush();
            }
            AppEvent::Connected => {
                println!("Connected");
                if !contact_name_sync_requested {
                    contact_name_sync_requested = true;
                    match commands.send(RuntimeCommand::SyncContactNames) {
                        Ok(()) => println!("Syncing contact names"),
                        Err(error) => eprintln!("Contact name sync failed to queue: {error}"),
                    }
                }
            }
            AppEvent::LoggedOut { reason } => {
                println!("Logged out: {reason}");
            }
            AppEvent::Error { message } => {
                eprintln!("Error: {message}");
            }
            AppEvent::HistoryChat(chat) => {
                println!(
                    "Imported {} text messages from {}",
                    chat.messages.len(),
                    chat.title.unwrap_or(chat.jid)
                );
            }
            AppEvent::TextMessage(message) => {
                println!(
                    "{}/{}: {}",
                    message.sender_display_name, message.chat_jid, message.text
                );
            }
            AppEvent::MessageReaction(reaction) => {
                println!(
                    "{}/{} reacted {}",
                    reaction.chat_jid, reaction.message_id, reaction.emoji
                );
            }
            AppEvent::ProfilePicture(update) => {
                println!("Loaded profile picture for {}", update.jid);
            }
            AppEvent::GroupMetadata { groups } => {
                println!("Loaded {} participating groups", groups.len());
            }
            AppEvent::ContactName(update) => {
                println!(
                    "Loaded contact name {} for {} JID(s)",
                    update.name,
                    update.jids.len()
                );
            }
            AppEvent::ContactNameSyncFinished { names, collections } => {
                println!("Contact sync loaded {names} names from {collections} collections");
            }
            AppEvent::MessageEdited {
                chat_jid,
                message_id,
                ..
            } => {
                println!("Edited {message_id} in {chat_jid}");
            }
            AppEvent::MessageSent {
                chat_jid,
                message_id,
                ..
            } => {
                println!("Sent {message_id} in {chat_jid}");
            }
            AppEvent::MessageSendFailed {
                chat_jid,
                local_id,
                message,
            } => {
                eprintln!("Send {local_id} in {chat_jid} failed: {message}");
            }
            AppEvent::MessageDeleted {
                chat_jid,
                message_id,
            } => {
                println!("Deleted {message_id} in {chat_jid}");
            }
            AppEvent::CommandFailed { action, message } => {
                eprintln!("{action} failed: {message}");
            }
        }
    }

    Ok(())
}

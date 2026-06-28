use std::{
    io::{self, Write},
    sync::mpsc,
};

use anyhow::Result;
use whatsapp_text_viewer::{
    qr,
    runtime::{self, AppEvent, RuntimeConfig},
    tune_process_memory,
};

fn main() -> Result<()> {
    tune_process_memory();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();

    let (events_tx, events_rx) = mpsc::channel();
    let _commands = runtime::spawn_runtime(RuntimeConfig::default(), events_tx);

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
            AppEvent::GroupMetadata { groups } => {
                println!("Loaded {} participating groups", groups.len());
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

use std::{sync::mpsc::TryRecvError, time::Duration};

use gpui::{Context, Timer};

use crate::{
    qr,
    runtime::{AppEvent, RuntimeCommand},
};

use super::{viewer::WhatsAppViewer, ConnectionState};

const MEMORY_LOG_TARGET: &str = "whatsapp_text_viewer::app_state::memory";
const CONTACT_LOG_TARGET: &str = "whatsapp_text_viewer::contact_names";

impl WhatsAppViewer {
    pub(super) fn start_event_loop(cx: &mut Context<Self>) {
        cx.spawn(async |this, cx| loop {
            let is_alive = cx
                .update(|cx| {
                    this.update(cx, |viewer, cx| {
                        if viewer.drain_events() {
                            cx.notify();
                        }
                    })
                    .is_ok()
                })
                .unwrap_or(false);

            if !is_alive {
                break;
            }

            Timer::after(Duration::from_millis(100)).await;
        })
        .detach();
    }

    fn drain_events(&mut self) -> bool {
        let mut changed = false;

        loop {
            match self.events_rx.try_recv() {
                Ok(event) => {
                    self.apply_event(event);
                    changed = true;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if !self.worker_finished {
                        self.worker_finished = true;
                        if !matches!(
                            self.state,
                            ConnectionState::LoggedOut(_) | ConnectionState::Error(_)
                        ) {
                            self.state = ConnectionState::Stopped;
                        }
                        changed = true;
                    }
                    break;
                }
            }
        }

        changed
    }

    fn apply_event(&mut self, event: AppEvent) {
        let should_persist = match event {
            AppEvent::Qr { code, timeout_secs } => {
                self.qr_timeout_secs = Some(timeout_secs);
                match qr::render_qr_matrix(&code) {
                    Ok(matrix) => {
                        self.qr_matrix = Some(matrix);
                        self.qr_render_error = None;
                    }
                    Err(error) => {
                        self.qr_matrix = None;
                        self.qr_render_error = Some(format!("QR render failed: {error}"));
                    }
                }
                self.qr_code = Some(code);
                self.state = ConnectionState::WaitingForQr;
                false
            }
            AppEvent::Connected => {
                self.state = ConnectionState::Connected;
                self.qr_code = None;
                self.qr_matrix = None;
                self.qr_render_error = None;
                self.qr_timeout_secs = None;
                if !self.contact_name_sync_requested {
                    self.contact_name_sync_requested = true;
                    match self.command_tx.send(RuntimeCommand::SyncContactNames) {
                        Ok(()) => {
                            log::debug!(
                                target: CONTACT_LOG_TARGET,
                                "queued contact-name app-state sync after connect",
                            );
                            self.command_status = Some("Syncing contact names".to_string());
                        }
                        Err(error) => {
                            log::warn!(
                                target: CONTACT_LOG_TARGET,
                                "failed to queue contact-name app-state sync: {error}",
                            );
                            self.command_status =
                                Some(format!("Contact name sync failed to queue: {error}"));
                        }
                    }
                }
                self.sync_profile_pictures();
                false
            }
            AppEvent::LoggedOut { reason } => {
                self.state = ConnectionState::LoggedOut(reason);
                self.qr_code = None;
                self.qr_matrix = None;
                self.qr_render_error = None;
                self.qr_timeout_secs = None;
                false
            }
            AppEvent::Error { message } => {
                self.state = ConnectionState::Error(message);
                false
            }
            AppEvent::HistoryChat(chat) => {
                let chat_jid = chat.jid.clone();
                let count = self.chat.import_history_chat(chat);
                if count > 0 && self.chat.selected_chat.as_deref() == Some(chat_jid.as_str()) {
                    self.message_list_state
                        .reset(self.chat.selected_message_count());
                }
                self.sync_profile_pictures();
                self.command_status = Some(format!("Imported {count} messages"));
                true
            }
            AppEvent::TextMessage(message) => {
                let chat_jid = message.chat_jid.clone();
                let message_id = message.id.clone();
                let selected = self.chat.selected_chat.as_deref() == Some(chat_jid.as_str());
                let merged = self.chat.merge_text_message(message);
                if merged && selected {
                    let index = self
                        .chat
                        .message_position(&chat_jid, &message_id)
                        .unwrap_or_else(|| self.message_list_state.item_count());
                    self.message_list_state.splice(index..index, 1);
                }
                if merged {
                    self.sync_profile_pictures();
                }
                merged
            }
            AppEvent::MessageReaction(reaction) => {
                let chat_jid = reaction.chat_jid.clone();
                let message_id = reaction.message_id.clone();
                let applied = self.chat.apply_reaction(reaction);
                if applied {
                    self.invalidate_message_row(&chat_jid, &message_id);
                }
                applied
            }
            AppEvent::ProfilePicture(update) => {
                let jid = update.jid.clone();
                let applied = self.chat.apply_profile_picture(update);
                if applied {
                    self.invalidate_profile_picture_image(&jid);
                    self.cache_profile_picture_image(&jid);
                    self.message_list_state
                        .reset(self.chat.selected_message_count());
                    self.command_status = Some(format!("Loaded profile picture for {jid}"));
                }
                applied
            }
            AppEvent::GroupMetadata { groups } => {
                self.chat.apply_group_metadata(groups);
                self.sync_profile_pictures();
                true
            }
            AppEvent::ContactName(update) => {
                log::debug!(
                    target: CONTACT_LOG_TARGET,
                    "applying contact-name update input_jids={} name_chars={}",
                    update.jids.len(),
                    update.name.chars().count(),
                );
                let applied = self.chat.apply_contact_name(update);
                log::debug!(
                    target: CONTACT_LOG_TARGET,
                    "contact-name update applied={applied}",
                );
                if applied {
                    self.message_list_state
                        .reset(self.chat.selected_message_count());
                }
                applied
            }
            AppEvent::ContactNameSyncFinished { names, collections } => {
                log::debug!(
                    target: CONTACT_LOG_TARGET,
                    "contact-name app-state sync finished names={} collections={}",
                    names,
                    collections,
                );
                self.command_status = Some(format!(
                    "Contact sync: {names} names from {collections} collections"
                ));
                false
            }
            AppEvent::MessageEdited {
                chat_jid,
                message_id,
                text,
            } => {
                let applied = self.chat.apply_edit(&chat_jid, &message_id, text);
                if applied {
                    self.invalidate_message_row(&chat_jid, &message_id);
                    self.command_status = Some("Edited".to_string());
                }
                applied
            }
            AppEvent::MessageSent {
                chat_jid,
                local_id,
                message_id,
                sender,
            } => {
                let selected = self.chat.selected_chat.as_deref() == Some(chat_jid.as_str());
                let previous_count = self.chat.selected_message_count();
                let applied =
                    self.chat
                        .mark_message_sent(&chat_jid, &local_id, message_id.clone(), sender);
                if applied {
                    if selected && self.chat.selected_message_count() != previous_count {
                        self.message_list_state
                            .reset(self.chat.selected_message_count());
                    } else {
                        self.invalidate_message_row(&chat_jid, &message_id);
                    }
                    self.command_status = Some("Sent".to_string());
                }
                applied
            }
            AppEvent::MessageSendFailed {
                chat_jid,
                local_id,
                message,
            } => {
                let applied = self
                    .chat
                    .mark_message_failed(&chat_jid, &local_id, message.clone());
                if applied {
                    self.invalidate_message_row(&chat_jid, &local_id);
                    self.command_status = Some(format!("Send failed: {message}"));
                }
                applied
            }
            AppEvent::MessageDeleted {
                chat_jid,
                message_id,
            } => {
                let applied = self.chat.apply_delete(&chat_jid, &message_id);
                if applied {
                    self.invalidate_message_row(&chat_jid, &message_id);
                    self.chat.selected_message = None;
                    self.command_status = Some("Deleted".to_string());
                }
                applied
            }
            AppEvent::CommandFailed { action, message } => {
                self.command_status = Some(format!("{action} failed: {message}"));
                false
            }
        };

        if should_persist {
            self.save_chat_cache();
            self.log_store_memory_footprint();
        }
    }

    fn log_store_memory_footprint(&self) {
        if !log::log_enabled!(target: MEMORY_LOG_TARGET, log::Level::Debug) {
            return;
        }

        let footprint = self.chat.memory_footprint();
        log::debug!(
            target: MEMORY_LOG_TARGET,
            "chat store footprint chats={} messages={} index_entries={} seen_messages={} estimated_heap_bytes={}",
            footprint.chat_count,
            footprint.message_count,
            footprint.message_index_entries,
            footprint.seen_message_count,
            footprint.heap_bytes_estimate,
        );
    }
}

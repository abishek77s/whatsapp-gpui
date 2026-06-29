use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
    mem::size_of,
    ops::Range,
};

use serde::{Deserialize, Serialize};

use crate::model::{
    chat_title_from_jid, is_group_jid, ChatSummary, ComposeMode, ContactNameUpdate,
    GroupChatMetadata, IncomingChat, MessageMedia, MessageReaction, MessageStatus,
    ProfilePictureUpdate, TextMessage,
};

use super::InputTarget;

const CONTACT_LOG_TARGET: &str = "whatsapp_text_viewer::contact_names";

#[derive(Debug, Default)]
pub struct ChatStore {
    pub chats: Vec<ChatSummary>,
    pub messages: Vec<TextMessage>,
    pub selected_chat: Option<String>,
    pub selected_message: Option<String>,
    pub composer_text: String,
    pub compose_mode: ComposeMode,
    pub active_input: InputTarget,
    pub cursor_pos: usize,
    pub selected_range: Option<Range<usize>>,
    contact_names: HashMap<String, String>,
    profile_pictures: HashMap<String, String>,
    profile_picture_media: HashMap<String, crate::model::MessageMedia>,
    message_indices_by_chat: HashMap<String, Vec<usize>>,
    message_index_by_chat_and_id: HashMap<String, HashMap<String, usize>>,
    seen_messages: HashSet<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChatStoreMemoryFootprint {
    pub chat_count: usize,
    pub message_count: usize,
    pub message_index_entries: usize,
    pub seen_message_count: usize,
    pub heap_bytes_estimate: usize,
}

#[derive(Debug, Deserialize, Serialize)]
pub(super) struct PersistentChatStore {
    version: u32,
    chats: Vec<ChatSummary>,
    messages: Vec<TextMessage>,
    selected_chat: Option<String>,
    #[serde(default)]
    contact_names: HashMap<String, String>,
    #[serde(default)]
    profile_pictures: HashMap<String, String>,
    #[serde(default)]
    profile_picture_media: HashMap<String, MessageMedia>,
}

impl ChatStore {
    pub(super) fn from_persistent(persistent: PersistentChatStore) -> Self {
        let mut store = Self {
            chats: persistent.chats,
            messages: persistent.messages,
            selected_chat: persistent.selected_chat,
            contact_names: persistent.contact_names,
            profile_pictures: persistent.profile_pictures,
            profile_picture_media: persistent.profile_picture_media,
            ..Default::default()
        };

        store.apply_stored_contact_names();
        store.sort_messages();
        store.rebuild_message_index();
        store.rebuild_seen_messages();
        store.sort_chats();
        if store
            .selected_chat
            .as_deref()
            .is_some_and(|jid| !store.chats.iter().any(|chat| chat.jid == jid))
        {
            store.selected_chat = None;
        }
        store.select_first_chat_if_needed();
        store
    }

    pub(super) fn to_persistent(&self) -> PersistentChatStore {
        PersistentChatStore {
            version: 4,
            chats: self.chats.clone(),
            messages: self.messages.clone(),
            selected_chat: self.selected_chat.clone(),
            contact_names: self.contact_names.clone(),
            profile_pictures: self.profile_pictures.clone(),
            profile_picture_media: self.profile_picture_media.clone(),
        }
    }

    pub fn import_history_chat(&mut self, chat: IncomingChat) -> usize {
        let IncomingChat {
            jid: chat_jid,
            title,
            is_group,
            unread_count,
            messages,
            reactions,
        } = chat;
        let title = self.preferred_chat_title(&chat_jid, title.as_deref(), is_group);
        self.ensure_chat(&chat_jid, Some(title), is_group);

        let mut imported = 0;
        for mut message in messages {
            self.apply_contact_name_to_message(&mut message);
            let key = message_key(&message.chat_jid, &message.id, &message.sender);
            if self.seen_messages.insert(key) {
                self.messages.push(message);
                imported += 1;
            }
        }

        if imported > 0 {
            self.sort_messages();
            self.rebuild_message_index();
        }

        for reaction in reactions {
            self.apply_reaction(reaction);
        }

        if imported > 0 {
            self.refresh_chat_summary(&chat_jid);
            self.select_first_chat_if_needed();
        }

        if let Some(summary) = self
            .chats
            .iter_mut()
            .find(|summary| summary.jid == chat_jid)
        {
            summary.unread_count = unread_count;
        }
        self.sort_chats();
        imported
    }

    pub fn merge_text_message(&mut self, message: TextMessage) -> bool {
        self.merge_text_message_with_unread(message, true)
    }

    pub fn apply_group_metadata(&mut self, groups: Vec<GroupChatMetadata>) {
        for group in groups {
            self.ensure_chat(&group.jid, Some(group.title), true);
            if let Some(summary) = self
                .chats
                .iter_mut()
                .find(|summary| summary.jid == group.jid)
            {
                summary.participant_count = Some(group.participant_count);
            }
        }
        self.sort_chats();
    }

    pub fn apply_contact_name(&mut self, update: ContactNameUpdate) -> bool {
        let input_jids = update.jids.len();
        let Some(name) = non_empty_trimmed(&update.name) else {
            log::debug!(
                target: CONTACT_LOG_TARGET,
                "ignored contact-name update with empty name input_jids={input_jids}",
            );
            return false;
        };

        let mut changed = false;
        let mut stored_jids = 0;
        let mut unchanged_jids = 0;
        let mut invalid_jids = 0;
        for jid in update.jids {
            let Some(jid) = normalized_contact_jid(&jid) else {
                invalid_jids += 1;
                continue;
            };
            if self.contact_names.get(jid.as_str()) != Some(&name) {
                self.contact_names.insert(jid, name.clone());
                changed = true;
                stored_jids += 1;
            } else {
                unchanged_jids += 1;
            }
        }

        let applied_existing = self.apply_stored_contact_names();
        changed |= applied_existing;
        log::debug!(
            target: CONTACT_LOG_TARGET,
            "processed contact-name update input_jids={} stored_jids={} unchanged_jids={} invalid_jids={} known_contacts={} name_chars={} applied_existing={} changed={}",
            input_jids,
            stored_jids,
            unchanged_jids,
            invalid_jids,
            self.contact_names.len(),
            name.chars().count(),
            applied_existing,
            changed,
        );
        if changed {
            self.sort_chats();
        }
        changed
    }

    pub fn apply_edit(&mut self, chat_jid: &str, message_id: &str, text: String) -> bool {
        let Some(index) = self.message_index(chat_jid, message_id) else {
            return false;
        };
        let message = &mut self.messages[index];

        message.text = text;
        message.status = MessageStatus::Edited;
        self.refresh_chat_summary(chat_jid);
        true
    }

    pub fn apply_delete(&mut self, chat_jid: &str, message_id: &str) -> bool {
        let Some(index) = self.message_index(chat_jid, message_id) else {
            return false;
        };
        let message = &mut self.messages[index];

        message.text = "This message was deleted".to_string();
        message.status = MessageStatus::Deleted;
        self.refresh_chat_summary(chat_jid);
        true
    }

    pub fn apply_reaction(&mut self, reaction: MessageReaction) -> bool {
        let Some(index) = self.message_index(&reaction.chat_jid, &reaction.message_id) else {
            return false;
        };

        let emoji = reaction.emoji.trim();
        if emoji.is_empty() {
            let changed = !self.messages[index].reactions.is_empty();
            self.messages[index].reactions.clear();
            return changed;
        }

        if self.messages[index]
            .reactions
            .iter()
            .any(|existing| existing == emoji)
        {
            return false;
        }

        self.messages[index].reactions.push(emoji.to_string());
        true
    }

    pub fn apply_profile_picture(&mut self, update: ProfilePictureUpdate) -> bool {
        let jid = update.jid.trim();
        let url = update.url.trim();
        if jid.is_empty() || url.is_empty() {
            return false;
        }

        let mut changed = false;
        if self.profile_pictures.get(jid).map(String::as_str) != Some(url) {
            self.profile_pictures
                .insert(jid.to_string(), url.to_string());
            changed = true;
        }
        if let Some(media) = update.media {
            if self.profile_picture_media.get(jid) != Some(&media) {
                self.profile_picture_media.insert(jid.to_string(), media);
                changed = true;
            }
        }
        changed
    }

    pub fn profile_picture_url(&self, jid: &str) -> Option<&str> {
        self.profile_pictures.get(jid).map(String::as_str)
    }

    pub fn profile_picture_media(&self, jid: &str) -> Option<&crate::model::MessageMedia> {
        self.profile_picture_media.get(jid)
    }

    pub fn profile_picture_media_entries(&self) -> impl Iterator<Item = (&str, &MessageMedia)> {
        self.profile_picture_media
            .iter()
            .map(|(jid, media)| (jid.as_str(), media))
    }

    pub fn profile_picture_jids(&self) -> Vec<String> {
        let mut jids = HashSet::new();
        for chat in &self.chats {
            collect_profile_jid(&mut jids, &chat.jid);
        }
        for message in &self.messages {
            collect_profile_jid(&mut jids, &message.sender);
            collect_profile_jid(&mut jids, &message.chat_jid);
        }
        jids.into_iter().collect()
    }

    pub fn mark_message_sent(
        &mut self,
        chat_jid: &str,
        local_id: &str,
        message_id: String,
        sender: Option<String>,
    ) -> bool {
        let Some(index) = self.message_index(chat_jid, local_id) else {
            return false;
        };

        if let Some(existing_index) = self.message_index(chat_jid, &message_id) {
            if existing_index != index {
                self.messages.remove(index);
                if self.selected_message.as_deref() == Some(local_id) {
                    self.selected_message = Some(message_id);
                }
                self.rebuild_message_index();
                self.rebuild_seen_messages();
                self.refresh_chat_summary(chat_jid);
                return true;
            }
        }

        self.messages[index].id = message_id.clone();
        if let Some(sender) = sender.filter(|sender| !sender.trim().is_empty()) {
            self.messages[index].sender = sender;
        }
        self.messages[index].status = MessageStatus::Sent;
        if self.selected_message.as_deref() == Some(local_id) {
            self.selected_message = Some(message_id);
        }
        self.rebuild_message_index();
        self.rebuild_seen_messages();
        self.refresh_chat_summary(chat_jid);
        true
    }

    pub fn mark_message_failed(&mut self, chat_jid: &str, local_id: &str, error: String) -> bool {
        let Some(index) = self.message_index(chat_jid, local_id) else {
            return false;
        };

        self.messages[index].status = MessageStatus::Failed(error);
        self.refresh_chat_summary(chat_jid);
        true
    }

    pub fn select_chat(&mut self, jid: String) {
        if self.selected_chat.as_deref() != Some(jid.as_str()) {
            self.selected_message = None;
            self.clear_composition();
        }
        self.selected_chat = Some(jid.clone());
        if let Some(chat) = self.chats.iter_mut().find(|chat| chat.jid == jid) {
            chat.unread_count = 0;
        }
    }

    pub fn select_message(&mut self, message_id: String) {
        if self.selected_message.as_deref() == Some(message_id.as_str()) {
            self.selected_message = None;
        } else {
            self.selected_message = Some(message_id);
        }
    }

    pub fn selected_chat_summary(&self) -> Option<&ChatSummary> {
        let jid = self.selected_chat.as_deref()?;
        self.chats.iter().find(|chat| chat.jid == jid)
    }

    pub fn selected_message(&self) -> Option<&TextMessage> {
        let chat_jid = self.selected_chat.as_deref()?;
        let message_id = self.selected_message.as_deref()?;
        self.message_in_chat(chat_jid, message_id)
    }

    pub fn message_in_selected_chat(&self, message_id: &str) -> Option<&TextMessage> {
        let chat_jid = self.selected_chat.as_deref()?;
        self.message_in_chat(chat_jid, message_id)
    }

    fn message_in_chat(&self, chat_jid: &str, message_id: &str) -> Option<&TextMessage> {
        let index = self.message_index(chat_jid, message_id)?;
        self.messages.get(index)
    }

    pub fn selected_message_count(&self) -> usize {
        self.selected_chat
            .as_deref()
            .and_then(|chat_jid| self.message_indices_by_chat.get(chat_jid))
            .map_or(0, Vec::len)
    }

    pub fn selected_message_at(&self, index: usize) -> Option<&TextMessage> {
        let chat_jid = self.selected_chat.as_deref()?;
        let message_index = self.message_indices_by_chat.get(chat_jid)?.get(index)?;
        self.messages.get(*message_index)
    }

    pub fn message_position(&self, chat_jid: &str, message_id: &str) -> Option<usize> {
        self.message_indices_by_chat
            .get(chat_jid)?
            .iter()
            .enumerate()
            .find_map(|(position, index)| {
                (self.messages.get(*index)?.id == message_id).then_some(position)
            })
    }

    pub fn messages_for_selected_chat(&self) -> Vec<&TextMessage> {
        let Some(chat_jid) = self.selected_chat.as_deref() else {
            return Vec::new();
        };

        self.message_indices_by_chat
            .get(chat_jid)
            .into_iter()
            .flatten()
            .filter_map(|index| self.messages.get(*index))
            .collect()
    }

    fn merge_text_message_with_unread(
        &mut self,
        mut message: TextMessage,
        count_unread: bool,
    ) -> bool {
        self.apply_contact_name_to_message(&mut message);
        let key = message_key(&message.chat_jid, &message.id, &message.sender);
        if !self.seen_messages.insert(key) {
            return false;
        }

        self.ensure_chat(&message.chat_jid, None, is_group_jid(&message.chat_jid));

        if count_unread
            && !message.from_me
            && self.selected_chat.as_deref() != Some(message.chat_jid.as_str())
        {
            if let Some(chat) = self
                .chats
                .iter_mut()
                .find(|chat| chat.jid == message.chat_jid)
            {
                chat.unread_count = chat.unread_count.saturating_add(1);
            }
        }

        let chat_jid = message.chat_jid.clone();
        self.insert_message_sorted(message);
        self.rebuild_message_index();

        self.refresh_chat_summary(&chat_jid);
        self.select_first_chat_if_needed();

        true
    }

    fn ensure_chat(&mut self, jid: &str, title: Option<String>, is_group: bool) {
        if let Some(index) = self.chats.iter().position(|chat| chat.jid == jid) {
            let effective_group = self.chats[index].is_group || is_group;
            let preferred_title = self.preferred_chat_title(jid, title.as_deref(), effective_group);
            let chat = &mut self.chats[index];
            chat.title = preferred_title;
            chat.is_group = effective_group;
            return;
        }

        let preferred_title = self.preferred_chat_title(jid, title.as_deref(), is_group);
        self.chats
            .push(ChatSummary::new(jid.to_string(), preferred_title, is_group));
    }

    fn preferred_chat_title(
        &self,
        jid: &str,
        explicit_title: Option<&str>,
        is_group: bool,
    ) -> String {
        if !is_group {
            if let Some(name) = self.contact_name_for_jid(jid) {
                return name.to_string();
            }
        }

        explicit_title
            .and_then(non_empty_trimmed)
            .unwrap_or_else(|| chat_title_from_jid(jid))
    }

    fn contact_name_for_jid(&self, jid: &str) -> Option<&str> {
        self.contact_names.get(jid).map(String::as_str)
    }

    fn apply_stored_contact_names(&mut self) -> bool {
        let mut changed = false;
        let mut renamed_chats = 0;
        let mut renamed_sender_labels = 0;

        for index in 0..self.chats.len() {
            if self.chats[index].is_group {
                continue;
            }
            let jid = self.chats[index].jid.clone();
            let Some(name) = self.contact_name_for_jid(&jid).map(str::to_string) else {
                continue;
            };
            if self.chats[index].title != name {
                self.chats[index].title = name;
                changed = true;
                renamed_chats += 1;
            }
        }

        for index in 0..self.messages.len() {
            if self.messages[index].from_me {
                continue;
            }
            let sender = self.messages[index].sender.clone();
            let Some(name) = self.contact_name_for_jid(&sender).map(str::to_string) else {
                continue;
            };
            if self.messages[index].sender_display_name != name {
                self.messages[index].sender_display_name = name;
                changed = true;
                renamed_sender_labels += 1;
            }
        }

        log::debug!(
            target: CONTACT_LOG_TARGET,
            "applied stored contact names known_contacts={} renamed_chats={} renamed_sender_labels={} changed={}",
            self.contact_names.len(),
            renamed_chats,
            renamed_sender_labels,
            changed,
        );
        changed
    }

    fn apply_contact_name_to_message(&self, message: &mut TextMessage) {
        if message.from_me {
            return;
        }

        if let Some(name) = self.contact_name_for_jid(&message.sender) {
            message.sender_display_name = name.to_string();
        }
    }

    fn refresh_chat_summary(&mut self, chat_jid: &str) {
        let Some(last) = self
            .message_indices_by_chat
            .get(chat_jid)
            .and_then(|indices| indices.last())
            .and_then(|index| self.messages.get(*index))
        else {
            return;
        };

        if let Some(chat) = self.chats.iter_mut().find(|chat| chat.jid == chat_jid) {
            chat.last_message = Some(last.text.clone());
            chat.last_timestamp = last.timestamp;
        }
        self.sort_chats();
    }

    fn message_index(&self, chat_jid: &str, message_id: &str) -> Option<usize> {
        self.message_index_by_chat_and_id
            .get(chat_jid)?
            .get(message_id)
            .copied()
    }

    fn sort_messages(&mut self) {
        self.messages.sort_by(compare_messages);
    }

    fn insert_message_sorted(&mut self, message: TextMessage) {
        let index = self
            .messages
            .binary_search_by(|existing| compare_messages(existing, &message))
            .unwrap_or_else(|index| index);
        self.messages.insert(index, message);
    }

    fn rebuild_message_index(&mut self) {
        self.message_indices_by_chat.clear();
        self.message_index_by_chat_and_id.clear();
        for (index, message) in self.messages.iter().enumerate() {
            self.message_indices_by_chat
                .entry(message.chat_jid.clone())
                .or_default()
                .push(index);
            self.message_index_by_chat_and_id
                .entry(message.chat_jid.clone())
                .or_default()
                .entry(message.id.clone())
                .or_insert(index);
        }
    }

    fn rebuild_seen_messages(&mut self) {
        self.seen_messages.clear();
        for message in &self.messages {
            self.seen_messages
                .insert(message_key(&message.chat_jid, &message.id, &message.sender));
        }
    }

    fn select_first_chat_if_needed(&mut self) {
        if self.selected_chat.is_none() {
            if let Some(first_chat) = self.chats.first() {
                self.selected_chat = Some(first_chat.jid.clone());
            }
        }
    }

    fn sort_chats(&mut self) {
        self.chats.sort_by(|left, right| {
            right
                .last_timestamp
                .cmp(&left.last_timestamp)
                .then_with(|| left.title.cmp(&right.title))
        });
    }
}

impl ChatStore {
    pub fn memory_footprint(&self) -> ChatStoreMemoryFootprint {
        let chat_heap = self
            .chats
            .iter()
            .map(|chat| {
                chat.jid.capacity()
                    + chat.title.capacity()
                    + chat.last_message.as_ref().map_or(0, String::capacity)
            })
            .sum::<usize>();
        let message_heap = self
            .messages
            .iter()
            .map(|message| {
                message.id.capacity()
                    + message.chat_jid.capacity()
                    + message.sender.capacity()
                    + message.sender_display_name.capacity()
                    + message.text.capacity()
                    + message
                        .media
                        .as_ref()
                        .map_or(0, |media| media.bytes.capacity())
                    + message
                        .reactions
                        .iter()
                        .map(String::capacity)
                        .sum::<usize>()
                    + match &message.status {
                        MessageStatus::Failed(error) => error.capacity(),
                        _ => 0,
                    }
            })
            .sum::<usize>();
        let message_index_entries = self
            .message_index_by_chat_and_id
            .values()
            .map(HashMap::len)
            .sum::<usize>();
        let indices_heap = self
            .message_indices_by_chat
            .iter()
            .map(|(jid, indices)| jid.capacity() + indices.capacity() * size_of::<usize>())
            .sum::<usize>();
        let id_index_heap = self
            .message_index_by_chat_and_id
            .iter()
            .map(|(jid, ids)| {
                jid.capacity()
                    + ids.capacity() * (size_of::<String>() + size_of::<usize>())
                    + ids.keys().map(String::capacity).sum::<usize>()
            })
            .sum::<usize>();
        let seen_heap = self.seen_messages.capacity() * size_of::<String>()
            + self
                .seen_messages
                .iter()
                .map(String::capacity)
                .sum::<usize>();
        let contact_names_heap = self.contact_names.capacity() * 2 * size_of::<String>()
            + self
                .contact_names
                .iter()
                .map(|(jid, name)| jid.capacity() + name.capacity())
                .sum::<usize>();
        let profile_pictures_heap = self.profile_pictures.capacity() * 2 * size_of::<String>()
            + self
                .profile_pictures
                .iter()
                .map(|(jid, url)| jid.capacity() + url.capacity())
                .sum::<usize>();
        let profile_picture_media_heap = self.profile_picture_media.capacity()
            * (size_of::<String>() + size_of::<crate::model::MessageMedia>())
            + self
                .profile_picture_media
                .iter()
                .map(|(jid, media)| jid.capacity() + media.bytes.capacity())
                .sum::<usize>();
        let selected_heap = self.selected_chat.as_ref().map_or(0, String::capacity)
            + self.selected_message.as_ref().map_or(0, String::capacity)
            + self.composer_text.capacity()
            + match &self.compose_mode {
                ComposeMode::New => 0,
                ComposeMode::Reply(quoted) => {
                    quoted.id.capacity()
                        + quoted.sender.capacity()
                        + quoted.sender_display_name.capacity()
                        + quoted.text.capacity()
                }
                ComposeMode::Edit { message_id } => message_id.capacity(),
            };

        ChatStoreMemoryFootprint {
            chat_count: self.chats.len(),
            message_count: self.messages.len(),
            message_index_entries,
            seen_message_count: self.seen_messages.len(),
            heap_bytes_estimate: self.chats.capacity() * size_of::<ChatSummary>()
                + self.messages.capacity() * size_of::<TextMessage>()
                + self.message_indices_by_chat.capacity()
                    * (size_of::<String>() + size_of::<Vec<usize>>())
                + self.message_index_by_chat_and_id.capacity()
                    * (size_of::<String>() + size_of::<HashMap<String, usize>>())
                + chat_heap
                + message_heap
                + indices_heap
                + id_index_heap
                + seen_heap
                + contact_names_heap
                + profile_pictures_heap
                + profile_picture_media_heap
                + selected_heap,
        }
    }
}

fn compare_messages(left: &TextMessage, right: &TextMessage) -> Ordering {
    left.timestamp
        .cmp(&right.timestamp)
        .then_with(|| left.id.cmp(&right.id))
}

fn message_key(chat_jid: &str, id: &str, sender: &str) -> String {
    format!("{chat_jid}\0{id}\0{sender}")
}

fn normalized_contact_jid(jid: &str) -> Option<String> {
    let jid = jid.trim();
    if jid.is_empty() || !jid.contains('@') || is_group_jid(jid) {
        None
    } else {
        Some(jid.to_string())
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

fn collect_profile_jid(jids: &mut HashSet<String>, jid: &str) {
    let jid = jid.trim();
    if jid.contains('@') {
        jids.insert(jid.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::MessageKind;

    fn message(chat_jid: &str, id: &str, sender: &str, from_me: bool, text: &str) -> TextMessage {
        TextMessage {
            id: id.to_string(),
            chat_jid: chat_jid.to_string(),
            sender: sender.to_string(),
            sender_display_name: if from_me {
                "Me".to_string()
            } else {
                chat_title_from_jid(sender)
            },
            from_me,
            timestamp: 10,
            text: text.to_string(),
            kind: MessageKind::Text,
            reactions: Vec::new(),
            media: None,
            status: if from_me {
                MessageStatus::Sent
            } else {
                MessageStatus::Received
            },
        }
    }

    #[test]
    fn history_import_creates_chats_and_text_messages() {
        let mut store = ChatStore::default();

        let imported = store.import_history_chat(IncomingChat {
            jid: "123@s.whatsapp.net".to_string(),
            title: Some("Ada".to_string()),
            is_group: false,
            unread_count: 2,
            messages: vec![message(
                "123@s.whatsapp.net",
                "a",
                "123@s.whatsapp.net",
                false,
                "hi",
            )],
            reactions: Vec::new(),
        });

        assert_eq!(imported, 1);
        assert_eq!(store.chats.len(), 1);
        assert_eq!(store.chats[0].title, "Ada");
        assert_eq!(store.chats[0].unread_count, 2);
        assert_eq!(store.messages.len(), 1);
        assert_eq!(store.selected_chat.as_deref(), Some("123@s.whatsapp.net"));
    }

    #[test]
    fn live_messages_merge_into_existing_chats() {
        let mut store = ChatStore::default();
        store.import_history_chat(IncomingChat {
            jid: "123@s.whatsapp.net".to_string(),
            title: Some("Ada".to_string()),
            is_group: false,
            unread_count: 0,
            messages: vec![],
            reactions: Vec::new(),
        });

        assert!(store.merge_text_message(message(
            "123@s.whatsapp.net",
            "b",
            "123@s.whatsapp.net",
            false,
            "live"
        )));

        assert_eq!(store.chats.len(), 1);
        assert_eq!(store.messages.len(), 1);
        assert_eq!(store.chats[0].last_message.as_deref(), Some("live"));
    }

    #[test]
    fn duplicate_message_ids_are_ignored_for_same_chat_and_sender() {
        let mut store = ChatStore::default();
        let first = message(
            "123@s.whatsapp.net",
            "same",
            "123@s.whatsapp.net",
            false,
            "one",
        );
        let duplicate = message(
            "123@s.whatsapp.net",
            "same",
            "123@s.whatsapp.net",
            false,
            "two",
        );

        assert!(store.merge_text_message(first));
        assert!(!store.merge_text_message(duplicate));

        assert_eq!(store.messages.len(), 1);
        assert_eq!(store.messages[0].text, "one");
    }

    #[test]
    fn reactions_attach_to_target_message() {
        let mut store = ChatStore::default();
        assert!(store.merge_text_message(message(
            "123@s.whatsapp.net",
            "target",
            "123@s.whatsapp.net",
            false,
            "one",
        )));

        assert!(store.apply_reaction(MessageReaction {
            chat_jid: "123@s.whatsapp.net".to_string(),
            message_id: "target".to_string(),
            emoji: "👍".to_string(),
        }));
        assert_eq!(store.messages[0].reactions, vec!["👍"]);

        assert!(store.apply_reaction(MessageReaction {
            chat_jid: "123@s.whatsapp.net".to_string(),
            message_id: "target".to_string(),
            emoji: String::new(),
        }));
        assert!(store.messages[0].reactions.is_empty());
    }

    #[test]
    fn contact_name_update_renames_direct_chat_and_sender_labels() {
        let mut store = ChatStore::default();
        store.import_history_chat(IncomingChat {
            jid: "123@s.whatsapp.net".to_string(),
            title: None,
            is_group: false,
            unread_count: 0,
            messages: vec![message(
                "123@s.whatsapp.net",
                "direct",
                "123@s.whatsapp.net",
                false,
                "hi",
            )],
            reactions: Vec::new(),
        });
        store.import_history_chat(IncomingChat {
            jid: "1203630@g.us".to_string(),
            title: Some("Group Subject".to_string()),
            is_group: true,
            unread_count: 0,
            messages: vec![message(
                "1203630@g.us",
                "group",
                "123@s.whatsapp.net",
                false,
                "group hi",
            )],
            reactions: Vec::new(),
        });

        assert!(store.apply_contact_name(ContactNameUpdate {
            jids: vec!["123@s.whatsapp.net".to_string()],
            name: " Ada Lovelace ".to_string(),
        }));

        assert_eq!(
            store
                .chats
                .iter()
                .find(|chat| chat.jid == "123@s.whatsapp.net")
                .map(|chat| chat.title.as_str()),
            Some("Ada Lovelace")
        );
        assert_eq!(
            store
                .chats
                .iter()
                .find(|chat| chat.jid == "1203630@g.us")
                .map(|chat| chat.title.as_str()),
            Some("Group Subject")
        );
        assert!(store
            .messages
            .iter()
            .filter(|message| message.sender == "123@s.whatsapp.net")
            .all(|message| message.sender_display_name == "Ada Lovelace"));
    }

    #[test]
    fn stored_contact_name_applies_to_later_imports_and_live_messages() {
        let mut store = ChatStore::default();

        assert!(store.apply_contact_name(ContactNameUpdate {
            jids: vec!["123@s.whatsapp.net".to_string()],
            name: "Ada Lovelace".to_string(),
        }));

        store.import_history_chat(IncomingChat {
            jid: "123@s.whatsapp.net".to_string(),
            title: Some("Profile Tag".to_string()),
            is_group: false,
            unread_count: 0,
            messages: vec![message(
                "123@s.whatsapp.net",
                "history",
                "123@s.whatsapp.net",
                false,
                "history hi",
            )],
            reactions: Vec::new(),
        });
        assert!(store.merge_text_message(message(
            "1203630@g.us",
            "live-group",
            "123@s.whatsapp.net",
            false,
            "live group hi"
        )));

        assert_eq!(
            store
                .chats
                .iter()
                .find(|chat| chat.jid == "123@s.whatsapp.net")
                .map(|chat| chat.title.as_str()),
            Some("Ada Lovelace")
        );
        assert_eq!(
            store
                .messages
                .iter()
                .find(|message| message.id == "history")
                .map(|message| message.sender_display_name.as_str()),
            Some("Ada Lovelace")
        );
        assert_eq!(
            store
                .messages
                .iter()
                .find(|message| message.id == "live-group")
                .map(|message| message.sender_display_name.as_str()),
            Some("Ada Lovelace")
        );
    }

    #[test]
    fn reply_mode_keeps_sender_jid_and_display_name() {
        let mut store = ChatStore::default();
        let mut incoming = message(
            "1203630@g.us",
            "reply-target",
            "123@s.whatsapp.net",
            false,
            "hi",
        );
        incoming.sender_display_name = "Ada".to_string();

        store.merge_text_message(incoming);
        store.select_chat("1203630@g.us".to_string());
        store.select_message("reply-target".to_string());

        assert!(store.start_reply());
        let ComposeMode::Reply(quoted) = &store.compose_mode else {
            panic!("expected reply mode");
        };
        assert_eq!(quoted.sender, "123@s.whatsapp.net");
        assert_eq!(quoted.sender_display_name, "Ada");
    }

    #[test]
    fn edit_updates_the_correct_sent_message() {
        let mut store = ChatStore::default();
        store.merge_text_message(message("123@s.whatsapp.net", "mine", "me", true, "before"));
        store.merge_text_message(message(
            "123@s.whatsapp.net",
            "theirs",
            "123@s.whatsapp.net",
            false,
            "other",
        ));

        assert!(store.apply_edit("123@s.whatsapp.net", "mine", "after".to_string()));

        let edited = store
            .messages
            .iter()
            .find(|message| message.id == "mine")
            .unwrap();
        assert_eq!(edited.text, "after");
        assert_eq!(edited.status, MessageStatus::Edited);
        assert_eq!(
            store
                .messages
                .iter()
                .find(|message| message.id == "theirs")
                .unwrap()
                .text,
            "other"
        );
    }

    #[test]
    fn selected_chat_message_lookup_finds_edit_target_text() {
        let mut store = ChatStore::default();
        store.merge_text_message(message("123@s.whatsapp.net", "mine", "me", true, "message"));
        store.select_chat("123@s.whatsapp.net".to_string());
        store.select_message("mine".to_string());

        assert!(store.start_edit());
        let ComposeMode::Edit { message_id } = &store.compose_mode else {
            panic!("expected edit mode");
        };

        assert_eq!(
            store
                .message_in_selected_chat(message_id)
                .map(|message| message.text.as_str()),
            Some("message")
        );
    }

    #[test]
    fn delete_marks_the_correct_sent_message() {
        let mut store = ChatStore::default();
        store.merge_text_message(message("123@s.whatsapp.net", "mine", "me", true, "before"));

        assert!(store.apply_delete("123@s.whatsapp.net", "mine"));

        let deleted = store
            .messages
            .iter()
            .find(|message| message.id == "mine")
            .unwrap();
        assert_eq!(deleted.status, MessageStatus::Deleted);
        assert_eq!(deleted.text, "This message was deleted");
    }

    #[test]
    fn pending_sent_message_is_reconciled_to_server_id() {
        let mut store = ChatStore::default();
        let mut pending = message("123@s.whatsapp.net", "local-1", "me", true, "hello");
        pending.status = MessageStatus::Sending;
        store.merge_text_message(pending);
        store.select_chat("123@s.whatsapp.net".to_string());
        store.select_message("local-1".to_string());

        assert!(store.mark_message_sent(
            "123@s.whatsapp.net",
            "local-1",
            "server-1".to_string(),
            Some("15551234567@s.whatsapp.net".to_string())
        ));

        assert_eq!(store.messages.len(), 1);
        assert_eq!(store.messages[0].id, "server-1");
        assert_eq!(store.messages[0].sender, "15551234567@s.whatsapp.net");
        assert_eq!(store.messages[0].status, MessageStatus::Sent);
        assert_eq!(store.selected_message.as_deref(), Some("server-1"));
        assert!(store
            .message_index("123@s.whatsapp.net", "local-1")
            .is_none());
        assert!(store
            .message_index("123@s.whatsapp.net", "server-1")
            .is_some());
    }

    #[test]
    fn pending_sent_message_collapses_if_server_echo_arrived_first() {
        let mut store = ChatStore::default();
        let mut pending = message("123@s.whatsapp.net", "local-1", "me", true, "hello");
        pending.status = MessageStatus::Sending;
        store.merge_text_message(pending);
        store.merge_text_message(message(
            "123@s.whatsapp.net",
            "server-1",
            "15551234567@s.whatsapp.net",
            true,
            "hello",
        ));
        store.select_chat("123@s.whatsapp.net".to_string());
        store.select_message("local-1".to_string());

        assert!(store.mark_message_sent(
            "123@s.whatsapp.net",
            "local-1",
            "server-1".to_string(),
            Some("15551234567@s.whatsapp.net".to_string())
        ));

        assert_eq!(store.messages.len(), 1);
        assert_eq!(store.messages[0].id, "server-1");
        assert_eq!(store.selected_message.as_deref(), Some("server-1"));
    }

    #[test]
    fn pending_send_failure_marks_message_failed() {
        let mut store = ChatStore::default();
        let mut pending = message("123@s.whatsapp.net", "local-1", "me", true, "hello");
        pending.status = MessageStatus::Sending;
        store.merge_text_message(pending);

        assert!(store.mark_message_failed(
            "123@s.whatsapp.net",
            "local-1",
            "network down".to_string()
        ));

        assert_eq!(
            store.messages[0].status,
            MessageStatus::Failed("network down".to_string())
        );
        assert!(store
            .message_index("123@s.whatsapp.net", "local-1")
            .is_some());
    }

    #[test]
    fn memory_footprint_counts_messages_and_indexes() {
        let mut store = ChatStore::default();
        store.import_history_chat(IncomingChat {
            jid: "123@s.whatsapp.net".to_string(),
            title: Some("Ada".to_string()),
            is_group: false,
            unread_count: 0,
            messages: vec![
                message("123@s.whatsapp.net", "a", "123@s.whatsapp.net", false, "hi"),
                message("123@s.whatsapp.net", "b", "me", true, "hello"),
            ],
            reactions: Vec::new(),
        });

        let footprint = store.memory_footprint();

        assert_eq!(footprint.chat_count, 1);
        assert_eq!(footprint.message_count, 2);
        assert_eq!(footprint.message_index_entries, 2);
        assert_eq!(footprint.seen_message_count, 2);
        assert!(footprint.heap_bytes_estimate >= 2 * size_of::<TextMessage>());
    }

    #[test]
    fn memory_footprint_stays_bounded_for_indexed_message_history() {
        let mut store = ChatStore::default();

        for chat_ix in 0..5 {
            let jid = format!("chat-{chat_ix}@s.whatsapp.net");
            let messages = (0..200)
                .map(|message_ix| {
                    message(
                        &jid,
                        &format!("m-{chat_ix}-{message_ix:03}"),
                        &jid,
                        false,
                        &format!("message {chat_ix} {message_ix}"),
                    )
                })
                .collect();

            store.import_history_chat(IncomingChat {
                jid,
                title: Some(format!("Chat {chat_ix}")),
                is_group: false,
                unread_count: 0,
                messages,
                reactions: Vec::new(),
            });
        }

        store.select_chat("chat-3@s.whatsapp.net".to_string());
        let footprint = store.memory_footprint();

        assert_eq!(footprint.chat_count, 5);
        assert_eq!(footprint.message_count, 1000);
        assert_eq!(footprint.message_index_entries, 1000);
        assert_eq!(footprint.seen_message_count, 1000);
        assert_eq!(store.selected_message_count(), 200);
        assert_eq!(
            store
                .selected_message_at(199)
                .map(|message| message.id.as_str()),
            Some("m-3-199")
        );
        assert!(
            footprint.heap_bytes_estimate < 8 * 1024 * 1024,
            "unexpected chat-store footprint: {footprint:?}"
        );
    }

    #[test]
    fn detects_group_and_direct_chats_from_jids() {
        assert!(is_group_jid("1203630@g.us"));
        assert!(!is_group_jid("15551234567@s.whatsapp.net"));
    }
}

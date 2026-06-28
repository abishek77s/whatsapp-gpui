use crate::model::{ComposeMode, MessageStatus, QuotedMessage};

use super::{chat_store::ChatStore, InputTarget};

impl ChatStore {
    pub fn start_reply(&mut self) -> bool {
        let Some(message) = self.selected_message().cloned() else {
            return false;
        };

        self.compose_mode = ComposeMode::Reply(QuotedMessage {
            id: message.id,
            sender: message.sender,
            sender_display_name: message.sender_display_name,
            text: message.text,
        });
        self.composer_text.clear();
        self.cursor_pos = 0;
        self.selected_range = None;
        true
    }

    pub fn start_edit(&mut self) -> bool {
        let Some(message) = self.selected_message().cloned() else {
            return false;
        };
        if !message.from_me || message.status == MessageStatus::Deleted {
            return false;
        }

        self.compose_mode = ComposeMode::Edit {
            message_id: message.id,
        };
        self.composer_text = message.text;
        self.cursor_pos = self.composer_text.len();
        self.selected_range = None;
        true
    }

    pub fn clear_composition(&mut self) {
        self.compose_mode = ComposeMode::New;
        self.composer_text.clear();
        self.cursor_pos = 0;
        self.selected_range = None;
    }

    pub fn focus_input(&mut self, target: InputTarget) {
        self.active_input = target;
        self.clear_selection();
        self.cursor_pos = self.active_text().len();
    }

    pub fn active_text(&self) -> &str {
        match self.active_input {
            InputTarget::Composer => &self.composer_text,
        }
    }

    fn active_text_mut(&mut self) -> &mut String {
        match self.active_input {
            InputTarget::Composer => &mut self.composer_text,
        }
    }

    pub fn insert_char(&mut self, c: char) {
        self.replace_selection("");
        self.clamp_cursor();
        let cursor_pos = self.cursor_pos;
        self.active_text_mut().insert(cursor_pos, c);
        self.cursor_pos = cursor_pos + c.len_utf8();
    }

    pub fn insert_str(&mut self, text: &str) {
        self.replace_selection("");
        self.clamp_cursor();
        let cursor_pos = self.cursor_pos;
        self.active_text_mut().insert_str(cursor_pos, text);
        self.cursor_pos = cursor_pos + text.len();
    }

    pub fn select_all(&mut self) {
        self.selected_range = Some(0..self.active_text().len());
        self.cursor_pos = self.active_text().len();
    }

    pub fn clear_selection(&mut self) {
        self.selected_range = None;
    }

    pub fn replace_selection(&mut self, replacement: &str) -> bool {
        let Some(range) = self.selected_range.take() else {
            return false;
        };

        if range.end > self.active_text().len() {
            self.cursor_pos = self.active_text().len();
            return false;
        }

        self.active_text_mut()
            .replace_range(range.clone(), replacement);
        self.cursor_pos = range.start + replacement.len();
        true
    }

    pub fn backspace(&mut self) {
        if self.replace_selection("") {
            return;
        }

        self.clamp_cursor();
        if self.cursor_pos > 0 {
            let cursor_pos = self.cursor_pos - 1;
            self.active_text_mut().remove(cursor_pos);
            self.cursor_pos = cursor_pos;
        }
    }

    pub fn delete(&mut self) {
        if self.replace_selection("") {
            return;
        }

        self.clamp_cursor();
        let cursor_pos = self.cursor_pos;
        if cursor_pos < self.active_text().len() {
            self.active_text_mut().remove(cursor_pos);
        }
    }

    pub fn move_left(&mut self) {
        if let Some(range) = self.selected_range.take() {
            self.cursor_pos = range.start;
        } else if self.cursor_pos > 0 {
            self.cursor_pos -= 1;
        }
    }

    pub fn move_right(&mut self) {
        if let Some(range) = self.selected_range.take() {
            self.cursor_pos = range.end;
        } else if self.cursor_pos < self.active_text().len() {
            self.cursor_pos += 1;
        }
    }

    pub fn move_home(&mut self) {
        self.clear_selection();
        self.cursor_pos = 0;
    }

    pub fn move_end(&mut self) {
        self.clear_selection();
        self.cursor_pos = self.active_text().len();
    }

    fn clamp_cursor(&mut self) {
        self.cursor_pos = self.cursor_pos.min(self.active_text().len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_replacement_moves_cursor_to_replacement_end() {
        let mut store = ChatStore::default();
        store.insert_str("hello world");
        store.selected_range = Some(6..11);

        assert!(store.replace_selection("gpui"));

        assert_eq!(store.composer_text, "hello gpui");
        assert_eq!(store.cursor_pos, "hello gpui".len());
        assert!(store.selected_range.is_none());
    }

    #[test]
    fn cursor_movement_collapses_selection_edges() {
        let mut store = ChatStore::default();
        store.insert_str("abcdef");
        store.selected_range = Some(2..5);

        store.move_left();
        assert_eq!(store.cursor_pos, 2);
        assert!(store.selected_range.is_none());

        store.selected_range = Some(1..4);
        store.move_right();
        assert_eq!(store.cursor_pos, 4);
        assert!(store.selected_range.is_none());
    }

    #[test]
    fn clear_composition_resets_reply_and_edit_state() {
        let mut store = ChatStore::default();
        store.compose_mode = ComposeMode::Edit {
            message_id: "m1".to_string(),
        };
        store.composer_text = "draft".to_string();
        store.cursor_pos = 5;
        store.selected_range = Some(0..5);

        store.clear_composition();

        assert_eq!(store.compose_mode, ComposeMode::New);
        assert!(store.composer_text.is_empty());
        assert_eq!(store.cursor_pos, 0);
        assert!(store.selected_range.is_none());
    }
}

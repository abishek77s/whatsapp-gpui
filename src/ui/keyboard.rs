use gpui::{Context, KeyDownEvent, Window};

use crate::app_state::WhatsAppViewer;

impl WhatsAppViewer {
    pub(super) fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keystroke = &event.keystroke;
        let key = keystroke.key.as_str();
        let modifiers = &keystroke.modifiers;

        if modifiers.secondary() && !modifiers.alt && !modifiers.function {
            match key {
                "a" | "A" => {
                    self.chat.select_all();
                    cx.notify();
                    return;
                }
                "v" | "V" => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                        let text = text.replace(['\n', '\r'], " ");
                        self.chat.insert_str(&text);
                        cx.notify();
                    }
                    return;
                }
                _ => {}
            }
        }

        match key {
            "enter" => {
                self.send_composer();
                cx.notify();
            }
            "escape" => {
                self.chat.clear_composition();
                self.chat.selected_message = None;
                cx.notify();
            }
            "backspace" => {
                self.chat.backspace();
                cx.notify();
            }
            "delete" => {
                self.chat.delete();
                cx.notify();
            }
            "left" => {
                self.chat.move_left();
                cx.notify();
            }
            "right" => {
                self.chat.move_right();
                cx.notify();
            }
            "home" => {
                self.chat.move_home();
                cx.notify();
            }
            "end" => {
                self.chat.move_end();
                cx.notify();
            }
            _ => {
                if let Some(key_char) = &keystroke.key_char {
                    for c in key_char.chars() {
                        self.chat.insert_char(c);
                    }
                    cx.notify();
                } else if key.len() == 1 {
                    let c = key.chars().next().unwrap();
                    if c.is_ascii_graphic() || c == ' ' {
                        self.chat.insert_char(c);
                        cx.notify();
                    }
                }
            }
        }
    }
}

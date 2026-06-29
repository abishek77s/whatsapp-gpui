mod cache;
mod chat_store;
mod composer_state;
mod events;
mod media_cache;
mod sqlite;
mod viewer;

pub use chat_store::{ChatStore, ChatStoreMemoryFootprint};
pub use media_cache::UiImageCache;
pub use viewer::WhatsAppViewer;

use gpui::Pixels;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectionState {
    Starting,
    WaitingForQr,
    Connected,
    LoggedOut(String),
    Error(String),
    Stopped,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum InputTarget {
    #[default]
    Composer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollbarTarget {
    ChatList,
    MessageList,
}

#[derive(Clone, Copy, Debug)]
pub struct ScrollbarDrag {
    pub target: ScrollbarTarget,
    pub thumb_offset: Pixels,
}

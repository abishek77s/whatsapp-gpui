use std::{cell::RefCell, collections::HashMap, sync::Arc};

use gpui::{Image, ImageFormat};

use crate::model::{MessageMedia, MessageMediaFormat};

#[derive(Debug, Default)]
pub struct UiImageCache {
    images: RefCell<HashMap<String, Arc<Image>>>,
}

impl UiImageCache {
    pub fn get_or_insert(&self, key: &str, media: &MessageMedia) -> Arc<Image> {
        if let Some(image) = self.images.borrow().get(key) {
            return image.clone();
        }

        let image = Arc::new(Image::from_bytes(
            image_format(media.format),
            media.bytes.clone(),
        ));
        self.images
            .borrow_mut()
            .insert(key.to_string(), image.clone());
        image
    }

    pub fn remove(&self, key: &str) {
        self.images.borrow_mut().remove(key);
    }
}

fn image_format(format: MessageMediaFormat) -> ImageFormat {
    match format {
        MessageMediaFormat::Png => ImageFormat::Png,
        MessageMediaFormat::Jpeg => ImageFormat::Jpeg,
        MessageMediaFormat::Webp => ImageFormat::Webp,
        MessageMediaFormat::Gif => ImageFormat::Gif,
    }
}

use std::{
    env,
    hint::black_box,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{Image, ImageFormat, SharedString};
use whatsapp_text_viewer::{
    app_state::{ChatStore, UiImageCache},
    model::{
        ChatSummary, IncomingChat, MessageKind, MessageMedia, MessageMediaFormat, MessageStatus,
        ProfilePictureUpdate, TextMessage,
    },
};

const TARGET_120HZ: Duration = Duration::from_nanos(8_333_333);

#[derive(Clone, Copy)]
struct BenchConfig {
    chats: usize,
    messages: usize,
    visible_chats: usize,
    visible_messages: usize,
    samples: usize,
    batch_size: usize,
    media_bytes: usize,
    sticker_every: usize,
}

impl Default for BenchConfig {
    fn default() -> Self {
        Self {
            chats: 800,
            messages: 40_000,
            visible_chats: 24,
            visible_messages: 96,
            samples: 500,
            batch_size: 8,
            media_bytes: 12 * 1024,
            sticker_every: 41,
        }
    }
}

#[derive(Clone, Copy)]
enum Mode {
    Legacy,
    Cached,
}

struct BenchResult {
    name: &'static str,
    frames: usize,
    p50: Duration,
    p95: Duration,
    max: Duration,
    fps_at_p95: f64,
}

fn main() {
    let config = BenchConfig::from_args();
    let store = build_store(config);

    let legacy = run_benchmark("legacy-media", Mode::Legacy, &store, config);
    let cached = run_benchmark("cached-media", Mode::Cached, &store, config);

    print_result(&legacy);
    print_result(&cached);
    println!(
        "target=120fps budget_per_frame={:.3}ms workload=chats:{} messages:{} visible:{}+{} frames:{}",
        TARGET_120HZ.as_secs_f64() * 1_000.0,
        config.chats,
        config.messages,
        config.visible_chats,
        config.visible_messages,
        cached.frames,
    );

    if cached.p95 > TARGET_120HZ {
        std::process::exit(1);
    }
}

impl BenchConfig {
    fn from_args() -> Self {
        let mut config = Self::default();
        let mut args = env::args().skip(1);
        while let Some(arg) = args.next() {
            let Some(value) = args.next() else {
                eprintln!("missing value for {arg}");
                std::process::exit(2);
            };
            let parsed = value.parse::<usize>().unwrap_or_else(|error| {
                eprintln!("invalid value for {arg}: {error}");
                std::process::exit(2);
            });
            match arg.as_str() {
                "--chats" => config.chats = parsed,
                "--messages" => config.messages = parsed,
                "--visible-chats" => config.visible_chats = parsed,
                "--visible-messages" => config.visible_messages = parsed,
                "--samples" => config.samples = parsed,
                "--batch-size" => config.batch_size = parsed.max(1),
                "--media-bytes" => config.media_bytes = parsed,
                "--sticker-every" => config.sticker_every = parsed,
                _ => {
                    eprintln!("unknown option {arg}");
                    std::process::exit(2);
                }
            }
        }
        config.visible_chats = config.visible_chats.min(config.chats.max(1));
        config.visible_messages = config.visible_messages.min(config.messages.max(1));
        config
    }
}

fn run_benchmark(
    name: &'static str,
    mode: Mode,
    store: &ChatStore,
    config: BenchConfig,
) -> BenchResult {
    let profile_cache = UiImageCache::default();
    let message_cache = UiImageCache::default();
    if matches!(mode, Mode::Cached) {
        prewarm_profile_images(store, &profile_cache);
    }

    for frame in 0..128 {
        frame_work(store, &profile_cache, &message_cache, mode, config, frame);
    }

    let mut samples = Vec::with_capacity(config.samples);
    for sample in 0..config.samples {
        let start = Instant::now();
        for batch in 0..config.batch_size {
            frame_work(
                store,
                &profile_cache,
                &message_cache,
                mode,
                config,
                sample * config.batch_size + batch,
            );
        }
        samples.push(start.elapsed() / config.batch_size as u32);
    }

    samples.sort_unstable();
    let p50 = percentile(&samples, 50);
    let p95 = percentile(&samples, 95);
    let max = samples.last().copied().unwrap_or_default();
    BenchResult {
        name,
        frames: config.samples * config.batch_size,
        p50,
        p95,
        max,
        fps_at_p95: 1.0 / p95.as_secs_f64(),
    }
}

fn frame_work(
    store: &ChatStore,
    profile_cache: &UiImageCache,
    message_cache: &UiImageCache,
    mode: Mode,
    config: BenchConfig,
    frame: usize,
) {
    let chat_span = store
        .chats
        .len()
        .saturating_sub(config.visible_chats)
        .max(1);
    let message_span = store
        .selected_message_count()
        .saturating_sub(config.visible_messages)
        .max(1);
    let chat_start = frame % chat_span;
    let message_start = (frame * 7) % message_span;
    let mut checksum = 0usize;

    for chat in &store.chats[chat_start..chat_start + config.visible_chats] {
        let title: SharedString = chat.title.clone().into();
        let preview: SharedString = chat
            .last_message
            .clone()
            .unwrap_or_else(|| chat.jid.clone())
            .into();
        let meta: SharedString = if chat.is_group {
            chat.participant_count
                .map(|count| format!("{count} members"))
                .unwrap_or_else(|| "Group".to_string())
                .into()
        } else {
            SharedString::new_static("Direct")
        };
        let avatar_label: SharedString = avatar_label(&chat.title).into();
        checksum ^= title.len() ^ preview.len() ^ meta.len() ^ avatar_label.len();
        checksum ^= image_id_for_jid(store, profile_cache, &chat.jid, mode);
    }

    for index in message_start..message_start + config.visible_messages {
        let Some(message) = store.selected_message_at(index) else {
            continue;
        };
        let sender: SharedString = message.sender_display_name.clone().into();
        let text: SharedString = message.text.clone().into();
        let status = message_status_text(&message.status);
        let avatar_label: SharedString = avatar_label(&message.sender_display_name).into();
        let reaction_text: SharedString = message.reactions.join(" ").into();
        checksum ^= sender.len()
            ^ text.len()
            ^ status.len()
            ^ avatar_label.len()
            ^ reaction_text.len()
            ^ usize::from(is_emoji_only(&message.text));
        checksum ^= image_id_for_jid(store, profile_cache, &message.sender, mode);
        if matches!(message.kind, MessageKind::Sticker) {
            checksum ^= image_id_for_message(message_cache, message, mode);
        }
    }

    black_box(checksum);
}

fn image_id_for_jid(store: &ChatStore, cache: &UiImageCache, jid: &str, mode: Mode) -> usize {
    let Some(media) = store.profile_picture_media(jid) else {
        return 0;
    };
    match mode {
        Mode::Legacy => legacy_image(media).id() as usize,
        Mode::Cached => cache.get_or_insert(jid, media).id() as usize,
    }
}

fn image_id_for_message(cache: &UiImageCache, message: &TextMessage, mode: Mode) -> usize {
    let Some(media) = message.media.as_ref() else {
        return 0;
    };
    match mode {
        Mode::Legacy => legacy_image(media).id() as usize,
        Mode::Cached => cache.get_or_insert(&message_media_key(message), media).id() as usize,
    }
}

fn legacy_image(media: &MessageMedia) -> Arc<Image> {
    Arc::new(Image::from_bytes(
        image_format(media.format),
        media.bytes.clone(),
    ))
}

fn message_media_key(message: &TextMessage) -> String {
    format!("{}\0{}", message.chat_jid, message.id)
}

fn prewarm_profile_images(store: &ChatStore, cache: &UiImageCache) {
    for (jid, media) in store.profile_picture_media_entries() {
        cache.get_or_insert(jid, media);
    }
}

fn build_store(config: BenchConfig) -> ChatStore {
    let mut store = ChatStore::default();
    let selected_jid = "selected@s.whatsapp.net".to_string();
    let messages = (0..config.messages)
        .map(|index| message(&selected_jid, index, config))
        .collect::<Vec<_>>();

    store.import_history_chat(IncomingChat {
        jid: selected_jid.clone(),
        title: Some("Selected Chat".to_string()),
        is_group: false,
        unread_count: 0,
        messages,
        reactions: Vec::new(),
    });

    store.chats.clear();
    for index in 0..config.chats {
        let jid = format!("chat-{index}@s.whatsapp.net");
        let mut chat = ChatSummary::new(&jid, format!("Chat {index:04}"), false);
        chat.last_message = Some(format!("last message preview {index}"));
        chat.last_timestamp = index as i64;
        chat.unread_count = (index % 7) as u32;
        store.chats.push(chat);
        store.apply_profile_picture(ProfilePictureUpdate {
            jid,
            url: format!("memory://chat/{index}"),
            media: Some(media(config.media_bytes, index as u8)),
        });
    }
    store.selected_chat = Some(selected_jid.clone());

    for index in 0..64 {
        let jid = sender_jid(index);
        store.apply_profile_picture(ProfilePictureUpdate {
            jid,
            url: format!("memory://sender/{index}"),
            media: Some(media(config.media_bytes, (index * 11) as u8)),
        });
    }

    store
}

fn message(chat_jid: &str, index: usize, config: BenchConfig) -> TextMessage {
    let sticker = config.sticker_every > 0 && index % config.sticker_every == 0;
    TextMessage {
        id: format!("m-{index:06}"),
        chat_jid: chat_jid.to_string(),
        sender: sender_jid(index),
        sender_display_name: format!("Sender {}", index % 64),
        from_me: index % 3 == 0,
        timestamp: index as i64,
        text: if sticker {
            "sticker received".to_string()
        } else {
            format!("message {index} with enough text to exercise row preparation and truncation")
        },
        kind: if sticker {
            MessageKind::Sticker
        } else {
            MessageKind::Text
        },
        reactions: if index % 17 == 0 {
            vec!["👍".to_string(), "😂".to_string()]
        } else {
            Vec::new()
        },
        media: sticker.then(|| media(config.media_bytes / 2, (index * 3) as u8)),
        status: if index % 5 == 0 {
            MessageStatus::Received
        } else {
            MessageStatus::Sent
        },
    }
}

fn sender_jid(index: usize) -> String {
    format!("sender-{}@s.whatsapp.net", index % 64)
}

fn media(len: usize, seed: u8) -> MessageMedia {
    let mut bytes = Vec::with_capacity(len);
    for index in 0..len {
        bytes.push(
            seed.wrapping_add(index as u8)
                .rotate_left((index % 8) as u32),
        );
    }
    MessageMedia {
        format: MessageMediaFormat::Png,
        bytes,
    }
}

fn avatar_label(name: &str) -> String {
    let mut initials = name
        .split_whitespace()
        .filter_map(|part| part.chars().next())
        .take(2)
        .collect::<String>();
    if initials.is_empty() {
        initials = "?".to_string();
    }
    initials.to_uppercase()
}

fn is_emoji_only(text: &str) -> bool {
    let mut meaningful = 0;
    for ch in text.chars().filter(|ch| !ch.is_whitespace()) {
        meaningful += 1;
        if meaningful > 6 || ch.is_ascii_alphanumeric() || ch.is_ascii_punctuation() {
            return false;
        }
    }
    meaningful > 0
}

fn message_status_text(status: &MessageStatus) -> SharedString {
    match status {
        MessageStatus::Received => SharedString::new_static("received"),
        MessageStatus::Sent => SharedString::new_static("sent"),
        MessageStatus::Sending => SharedString::new_static("sending"),
        MessageStatus::Failed(message) => format!("failed: {message}").into(),
        MessageStatus::Edited => SharedString::new_static("edited"),
        MessageStatus::Deleted => SharedString::new_static("deleted"),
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

fn percentile(samples: &[Duration], percentile: usize) -> Duration {
    if samples.is_empty() {
        return Duration::ZERO;
    }
    let index = ((samples.len() - 1) * percentile) / 100;
    samples[index]
}

fn print_result(result: &BenchResult) {
    println!(
        "{} frames={} p50={:.3}ms p95={:.3}ms max={:.3}ms p95_fps={:.1} budget={}",
        result.name,
        result.frames,
        result.p50.as_secs_f64() * 1_000.0,
        result.p95.as_secs_f64() * 1_000.0,
        result.max.as_secs_f64() * 1_000.0,
        result.fps_at_p95,
        if result.p95 <= TARGET_120HZ {
            "pass"
        } else {
            "fail"
        },
    );
}

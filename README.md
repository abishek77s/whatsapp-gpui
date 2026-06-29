## Warning

Using this project may violate WhatsApp's Terms of Service. 
I don't advice to use it and this project is experimental
Your WhatsApp account may become unusable, restricted, or banned.

This project is experimental and unofficial. It is not affiliated with,
endorsed by, or supported by WhatsApp or Meta.

# GPUI WhatsApp

This project was built in 3 hours using Codex in GPUI. I do not know how to
print `hello world` in Rust, but I was amazed by the Zed editor and wanted to
try GPUI.

Since WhatsApp moved to an Electron wrapper, I have been frustrated by the app
experience. I made this with zero prior Rust or GPUI knowledge, and the app
starts in about 1 second with a memory footprint of around 48 MB.

This is intentionally limited. I know there is no proper image, video, or call
support, and I am not planning to add those features.

I want Meta to see how easy it is to create a cross-platform native app now. Why
can't a multi-billion dollar company hire a few experienced developers and
make this properly? Once again, this project is not meant to make people use
this GPUI app. It is meant to show that building a fast native client is not as
hard as companies often make it sound.

## Benchmarks

Measured on 2026-06-29 with a release build at commit `30b075c`.

Environment:

- OS: Linux 6.19.9-arch1-1 x86_64
- CPU: AMD Ryzen 7 6800H with Radeon Graphics
- Rust: `rustc 1.94.1`

### App Startup and Memory

| Metric | Result | Notes |
| --- | ---: | --- |
| Startup to usable window | ~1 s | Release build |
| Resident memory after launch | ~35 MB RSS | Release build, app settled after startup |

### Synthetic UI Workload

Workload: 800 chats, 40,000 messages, 24 visible chats, 96 visible messages, and
4,000 measured frames. The 120 FPS p95 frame budget is 8.333 ms.

| Path | Frames | p50 | p95 | Max | p95 FPS | Budget |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| Legacy media allocation | 4,000 | 0.103 ms | 0.152 ms | 0.172 ms | 6,564.3 | Pass |
| Cached media reuse | 4,000 | 0.021 ms | 0.023 ms | 0.027 ms | 42,685.8 | Pass |

The cached media path is about 6.6x faster at p95 than rebuilding media images
on each pass.



## Thanks

Thanks to the projects that made this possible:

- [whatsmeow](https://github.com/tulir/whatsmeow)
- [whatsapp-rust](https://github.com/jlucaso1/whatsapp-rust)
- [wa-rs](https://github.com/homunbot/wa-rs)

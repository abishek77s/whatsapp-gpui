use gpui::{prelude::*, px, size, App, Application, Bounds, WindowBounds, WindowOptions};
use whatsapp_text_viewer::{app_state::WhatsAppViewer, tune_process_memory};

fn main() {
    tune_process_memory();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();

    Application::new().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(980.0), px(640.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |window, cx| {
                let app = cx.new(WhatsAppViewer::new);
                let focus_handle = app.read(cx).focus_handle.clone();
                window.focus(&focus_handle);
                app
            },
        )
        .unwrap();
        cx.activate(true);
    });
}

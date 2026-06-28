use gpui::{canvas, div, fill, point, prelude::*, px, rgb, size, Bounds, SharedString};

use crate::{
    app_state::{ConnectionState, WhatsAppViewer},
    qr::QrMatrix,
};

use super::palette::Palette;

enum QrRender {
    Matrix(QrMatrix),
    Error(String),
}

pub(super) fn pairing_strip(app: &WhatsAppViewer, palette: Palette) -> impl IntoElement {
    let state_text: SharedString = match &app.state {
        ConnectionState::Starting => "Opening session".into(),
        ConnectionState::WaitingForQr => app
            .qr_timeout_secs
            .map(|secs| format!("Scan QR within {secs}s"))
            .unwrap_or_else(|| "Scan QR".to_string())
            .into(),
        ConnectionState::Connected => "Linked session active".into(),
        ConnectionState::LoggedOut(reason) => format!("Logged out: {reason}").into(),
        ConnectionState::Error(message) => message.clone().into(),
        ConnectionState::Stopped => "Runtime stopped".into(),
    };

    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .p(px(10.0))
        .border_b_1()
        .border_color(palette.border)
        .child(
            div()
                .text_sm()
                .text_color(palette.text)
                .line_height(px(18.0))
                .child(state_text),
        )
        .when_some(
            app.qr_matrix
                .clone()
                .map(QrRender::Matrix)
                .or_else(|| app.qr_render_error.clone().map(QrRender::Error)),
            |this, qr| this.child(qr_render(qr, palette)),
        )
}

fn qr_render(qr: QrRender, palette: Palette) -> impl IntoElement {
    let base = div()
        .id("qr-render")
        .flex()
        .items_center()
        .justify_center()
        .w_full()
        .h(px(248.0))
        .flex_none()
        .p(px(10.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(palette.border)
        .bg(palette.editor);

    match qr {
        QrRender::Matrix(matrix) => base.child(qr_matrix(matrix)),
        QrRender::Error(error) => base
            .text_color(palette.danger)
            .text_xs()
            .font_family(".ZedMono")
            .line_height(px(16.0))
            .child(error),
    }
}

fn qr_matrix(matrix: QrMatrix) -> impl IntoElement {
    div()
        .id("qr-matrix")
        .size(px(224.0))
        .bg(rgb(0xffffff))
        .child(
            canvas(
                move |_, _, _| matrix,
                |canvas_bounds, matrix, window, _| {
                    window.paint_quad(fill(canvas_bounds, rgb(0xffffff)));

                    if matrix.width == 0 {
                        return;
                    }

                    let bounds_width = f32::from(canvas_bounds.size.width);
                    let bounds_height = f32::from(canvas_bounds.size.height);
                    let origin_left = f32::from(canvas_bounds.origin.x);
                    let origin_top = f32::from(canvas_bounds.origin.y);
                    let available_side = bounds_width.min(bounds_height);
                    let module_side = (available_side / matrix.width as f32).max(1.0);
                    let qr_side = module_side * matrix.width as f32;
                    let origin_x = origin_left + (bounds_width - qr_side) / 2.0;
                    let origin_y = origin_top + (bounds_height - qr_side) / 2.0;

                    for y in 0..matrix.width {
                        for x in 0..matrix.width {
                            if !matrix.modules[y * matrix.width + x] {
                                continue;
                            }

                            let cell_bounds = Bounds::new(
                                point(
                                    px(origin_x + x as f32 * module_side),
                                    px(origin_y + y as f32 * module_side),
                                ),
                                size(px(module_side), px(module_side)),
                            );
                            window.paint_quad(fill(cell_bounds, rgb(0x000000)));
                        }
                    }
                },
            )
            .size_full(),
        )
}

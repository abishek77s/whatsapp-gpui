use anyhow::Result;
use qrcode::{render::unicode, types::Color, QrCode};

#[derive(Clone, Debug)]
pub struct QrMatrix {
    pub width: usize,
    pub modules: Vec<bool>,
}

pub fn render_qr(payload: &str) -> Result<String> {
    let qr = QrCode::new(payload.as_bytes())?;
    Ok(qr.render::<unicode::Dense1x2>().quiet_zone(true).build())
}

pub fn render_qr_matrix(payload: &str) -> Result<QrMatrix> {
    let qr = QrCode::new(payload.as_bytes())?;
    let qr_width = qr.width();
    let quiet_zone = 4;
    let width = qr_width + quiet_zone * 2;
    let mut modules = vec![false; width * width];

    for y in 0..qr_width {
        for x in 0..qr_width {
            let target = (y + quiet_zone) * width + x + quiet_zone;
            modules[target] = qr[(x, y)] == Color::Dark;
        }
    }

    Ok(QrMatrix { width, modules })
}

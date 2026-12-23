//! 60,000-point UART 8N1 logic-analyzer waveform renderer (pixel-column envelope decimation
//! for >= 60 FPS drag/zoom) and `tiny-skia 0.11` + `png 0.17` 2x offscreen PNG exporter.

use std::fs::File;
use std::io::{self, BufWriter};
use std::path::Path;
use std::time::Instant;

use egui::{Color32, Pos2, Response, Sense, Stroke, Ui, Vec2};
use serialtool_core::UartWaveDecoder;
use tiny_skia::{Color, Paint, PathBuilder, Pixmap, Stroke as SkiaStroke, Transform};

/// Interactive pan/zoom viewport state for the 60,000-point UART waveform.
#[derive(Debug, Clone)]
pub struct WaveformViewState {
    pub t_min: f64,
    pub t_max: f64,
    pub auto_follow: bool,
}

impl Default for WaveformViewState {
    fn default() -> Self {
        Self {
            t_min: 0.0,
            t_max: 0.01, // 10ms default window
            auto_follow: false,
        }
    }
}

impl WaveformViewState {
    pub fn fit_to_decoder(&mut self, dec: &UartWaveDecoder) {
        if let (Some(first), Some(last)) = (dec.points.first(), dec.points.last()) {
            self.t_min = first.time_sec;
            self.t_max = last.time_sec.max(first.time_sec + 1e-4);
        }
    }
}

/// Draw the UART 8N1 square-wave canvas using pixel-column min/max decimation when zoomed out.
pub fn draw_waveform_canvas(
    ui: &mut Ui,
    dec: &UartWaveDecoder,
    state: &mut WaveformViewState,
    wave_color: Color32,
    bg_color: Color32,
    grid_color: Color32,
    height: f32,
) -> Response {
    let desired = Vec2::new(ui.available_width().max(200.0), height.max(120.0));
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click_and_drag());

    // Drag to pan
    if response.dragged() {
        let span = (state.t_max - state.t_min).max(1e-6);
        let dt = -(response.drag_delta().x as f64 / rect.width().max(1.0) as f64) * span;
        state.t_min += dt;
        state.t_max += dt;
        state.auto_follow = false;
    }

    // Mouse wheel to zoom around cursor
    if response.hovered() {
        let scroll_y = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll_y.abs() > 0.1 {
            let factor = if scroll_y > 0.0 { 0.85 } else { 1.18 };
            let span = (state.t_max - state.t_min).max(1e-6);
            let new_span = (span * factor).clamp(1e-5, 60.0);
            let anchor_frac = response
                .hover_pos()
                .map_or(0.5, |p| ((p.x - rect.left()) / rect.width().max(1.0)) as f64)
                .clamp(0.0, 1.0);
            let center = state.t_min + span * anchor_frac;
            state.t_min = center - new_span * anchor_frac;
            state.t_max = state.t_min + new_span;
            state.auto_follow = false;
        }
    }

    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, bg_color);
    painter.rect_stroke(
        rect,
        4.0,
        Stroke::new(1.0, grid_color),
        egui::StrokeKind::Inside,
    );

    let pad_y = 18.0;
    let y_high = rect.top() + pad_y;
    let y_low = rect.bottom() - pad_y;

    // Subtle vertical grid lines
    for i in 1..8 {
        let x = rect.left() + rect.width() * (i as f32 / 8.0);
        painter.line_segment(
            [Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())],
            Stroke::new(1.0, grid_color),
        );
    }

    if dec.points.len() < 2 {
        return response;
    }

    let t0 = state.t_min;
    let span = (state.t_max - state.t_min).max(1e-9);
    let width_px = rect.width().max(1.0);

    // Binary search visible slice
    let start_idx = dec
        .points
        .partition_point(|p| p.time_sec < t0)
        .saturating_sub(1);
    let end_idx = (dec
        .points
        .partition_point(|p| p.time_sec <= state.t_max)
        + 1)
    .min(dec.points.len());
    let visible = &dec.points[start_idx..end_idx];

    let stroke = Stroke::new(1.5, wave_color);
    let max_direct_points = (width_px as usize).saturating_mul(2);

    if visible.len() <= max_direct_points {
        let mut pts = Vec::with_capacity(visible.len());
        for p in visible {
            let x = rect.left() + (((p.time_sec - t0) / span) as f32) * width_px;
            let y = if p.level > 0.5 { y_high } else { y_low };
            pts.push(Pos2::new(x, y));
        }
        painter.add(egui::Shape::line(pts, stroke));
    } else {
        // Pixel-column envelope decimation: O(visible) single pass, <= width_px*2 segments!
        let cols = (width_px.ceil() as usize).max(1);
        let mut col_min = vec![f32::INFINITY; cols];
        let mut col_max = vec![f32::NEG_INFINITY; cols];
        for p in visible {
            let frac = ((p.time_sec - t0) / span) as f32;
            let col = ((frac * cols as f32).floor() as isize).clamp(0, cols as isize - 1) as usize;
            let y = if p.level > 0.5 { y_high } else { y_low };
            if y < col_min[col] {
                col_min[col] = y;
            }
            if y > col_max[col] {
                col_max[col] = y;
            }
        }
        let mut poly = Vec::with_capacity(cols * 2);
        for c in 0..cols {
            if col_min[c].is_finite() {
                let x = rect.left() + c as f32 + 0.5;
                poly.push(Pos2::new(x, col_min[c]));
                if (col_max[c] - col_min[c]).abs() > 0.5 {
                    poly.push(Pos2::new(x, col_max[c]));
                }
            }
        }
        painter.add(egui::Shape::line(poly, stroke));
    }

    // Hover crosshair
    if let Some(hp) = response.hover_pos() {
        let cross_stroke = Stroke::new(1.0, Color32::from_gray(160));
        painter.line_segment(
            [Pos2::new(hp.x, rect.top()), Pos2::new(hp.x, rect.bottom())],
            cross_stroke,
        );
    }

    response
}

/// Offscreen 2x PNG export via `tiny-skia 0.11` + `png 0.17`; returns export duration in milliseconds.
pub fn export_waveform_png(
    dec: &UartWaveDecoder,
    t_min: f64,
    t_max: f64,
    width: u32,
    height: u32,
    output_path: &Path,
) -> io::Result<f64> {
    let start = Instant::now();
    let w = width.max(320);
    let h = height.max(180);
    let mut pixmap = Pixmap::new(w, h)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid pixmap size"))?;
    pixmap.fill(Color::from_rgba8(242, 242, 247, 255));

    // Grid
    let mut grid_paint = Paint::default();
    grid_paint.set_color_rgba8(205, 205, 214, 255);
    let grid_stroke = SkiaStroke {
        width: 1.0,
        ..Default::default()
    };
    let mut gb = PathBuilder::new();
    for i in 1..8 {
        let x = (w as f32) * (i as f32 / 8.0);
        gb.move_to(x, 0.0);
        gb.line_to(x, h as f32);
    }
    if let Some(gp) = gb.finish() {
        pixmap.stroke_path(&gp, &grid_paint, &grid_stroke, Transform::identity(), None);
    }

    // Waveform path
    if dec.points.len() >= 2 {
        let span = (t_max - t_min).max(1e-9);
        let pad_y = (h as f32) * 0.15;
        let y_high = pad_y;
        let y_low = (h as f32) - pad_y;

        let start_idx = dec
            .points
            .partition_point(|p| p.time_sec < t_min)
            .saturating_sub(1);
        let end_idx = (dec.points.partition_point(|p| p.time_sec <= t_max) + 1).min(dec.points.len());
        let visible = &dec.points[start_idx..end_idx];

        let mut pb = PathBuilder::new();
        let mut first_pt = true;
        let cols = w as usize;
        if visible.len() <= cols * 2 {
            for p in visible {
                let x = (((p.time_sec - t_min) / span) as f32) * (w as f32);
                let y = if p.level > 0.5 { y_high } else { y_low };
                if first_pt {
                    pb.move_to(x, y);
                    first_pt = false;
                } else {
                    pb.line_to(x, y);
                }
            }
        } else {
            let mut col_min = vec![f32::INFINITY; cols];
            let mut col_max = vec![f32::NEG_INFINITY; cols];
            for p in visible {
                let frac = ((p.time_sec - t_min) / span) as f32;
                let c = ((frac * cols as f32).floor() as isize).clamp(0, cols as isize - 1) as usize;
                let y = if p.level > 0.5 { y_high } else { y_low };
                if y < col_min[c] {
                    col_min[c] = y;
                }
                if y > col_max[c] {
                    col_max[c] = y;
                }
            }
            for c in 0..cols {
                if col_min[c].is_finite() {
                    let x = c as f32 + 0.5;
                    if first_pt {
                        pb.move_to(x, col_min[c]);
                        first_pt = false;
                    } else {
                        pb.line_to(x, col_min[c]);
                    }
                    if (col_max[c] - col_min[c]).abs() > 0.5 {
                        pb.line_to(x, col_max[c]);
                    }
                }
            }
        }

        if let Some(path) = pb.finish() {
            let mut paint = Paint::default();
            paint.set_color_rgba8(0, 122, 255, 255);
            paint.anti_alias = true;
            let stroke = SkiaStroke {
                width: 2.0,
                ..Default::default()
            };
            pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
        }
    }

    if let Some(parent) = output_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = File::create(output_path)?;
    let w_buf = BufWriter::new(file);
    let mut encoder = png::Encoder::new(w_buf, w, h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .map_err(|e| io::Error::other(e.to_string()))?;
    writer
        .write_image_data(pixmap.data())
        .map_err(|e| io::Error::other(e.to_string()))?;

    Ok(start.elapsed().as_secs_f64() * 1000.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_60k_waveform_png_succeeds() {
        let dec = UartWaveDecoder::synthetic_60k(115_200);
        let dir = std::env::temp_dir();
        let out = dir.join(format!("st_wave_test_{}.png", std::process::id()));
        let t_max = dec.points.last().map_or(0.1, |p| p.time_sec);
        let ms = export_waveform_png(&dec, 0.0, t_max, 1920, 640, &out).unwrap();
        assert!(out.is_file());
        assert!(std::fs::metadata(&out).unwrap().len() > 1024);
        assert!(ms >= 0.0);
        let _ = std::fs::remove_file(&out);
    }
}

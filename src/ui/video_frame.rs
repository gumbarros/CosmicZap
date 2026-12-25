/// The part of a `width` by `height` picture that fills a circle: its
/// centred square, in texture coordinates.
pub fn square_uv(width: f32, height: f32) -> egui::Rect {
    if width <= 0.0 || height <= 0.0 {
        return egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
    }
    let side = width.min(height);
    let (u, v) = (side / width, side / height);
    egui::Rect::from_min_max(
        egui::pos2((1.0 - u) / 2.0, (1.0 - v) / 2.0),
        egui::pos2((1.0 + u) / 2.0, (1.0 + v) / 2.0),
    )
}

/// Points along a circle from twelve o'clock clockwise, covering `fraction`
/// of it: the progress ring around a video note.
pub fn arc(center: egui::Pos2, radius: f32, fraction: f32) -> Vec<egui::Pos2> {
    let fraction = fraction.clamp(0.0, 1.0);
    // About one point every three degrees.
    let steps = ((fraction * 120.0).ceil() as usize).max(1);
    (0..=steps)
        .map(|step| {
            let angle = std::f32::consts::TAU * fraction * step as f32 / steps as f32;
            egui::pos2(
                center.x + radius * angle.sin(),
                center.y - radius * angle.cos(),
            )
        })
        .collect()
}

pub fn texture(
    ctx: &egui::Context,
    frame: &std::sync::Arc<image::RgbaImage>,
) -> egui::TextureHandle {
    let id = egui::Id::unique("playing-video-frame");
    let cached = ctx.data_mut(|data| {
        data.get_temp::<(std::sync::Weak<image::RgbaImage>, egui::TextureHandle)>(id)
    });
    let source = std::sync::Arc::downgrade(frame);
    let texture = match cached {
        Some((previous, texture)) if previous.ptr_eq(&source) => return texture,
        Some((_, mut texture)) => {
            texture.set(super::texture_pixels(frame), egui::TextureOptions::LINEAR);
            texture
        }
        None => ctx.load_texture(
            "video-frame",
            super::texture_pixels(frame),
            egui::TextureOptions::LINEAR,
        ),
    };
    ctx.data_mut(|data| data.insert_temp(id, (source, texture.clone())));
    texture
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn each_window_uploads_the_current_frame_once() {
        let pixels = std::sync::Arc::new(image::RgbaImage::new(2, 2));
        for ctx in [egui::Context::default(), egui::Context::default()] {
            let first = texture(&ctx, &pixels);
            assert_eq!(first.resolution(), [2, 2]);
            assert_eq!(texture(&ctx, &pixels).id(), first.id());
            assert!(ctx.tex_manager().read().meta(first.id()).is_some());
        }
    }
    #[test]
    fn square_uv_crops_the_middle() {
        let wide = square_uv(1280.0, 720.0);
        assert!((wide.min.x - 0.21875).abs() < 1e-5);
        assert!((wide.max.x - 0.78125).abs() < 1e-5);
        assert_eq!((wide.min.y, wide.max.y), (0.0, 1.0));
        let tall = square_uv(480.0, 640.0);
        assert_eq!((tall.min.x, tall.max.x), (0.0, 1.0));
        assert!((tall.min.y - 0.125).abs() < 1e-5);
        let square = square_uv(400.0, 400.0);
        assert_eq!(
            square,
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0))
        );
    }

    #[test]
    fn arc_runs_clockwise_from_the_top() {
        let center = egui::pos2(100.0, 100.0);
        let quarter = arc(center, 50.0, 0.25);
        let first = quarter[0];
        let last = *quarter.last().unwrap();
        assert!((first - egui::pos2(100.0, 50.0)).length() < 1e-3);
        assert!((last - egui::pos2(150.0, 100.0)).length() < 1e-3);
        assert!(
            quarter
                .iter()
                .all(|point| ((*point - center).length() - 50.0).abs() < 1e-3)
        );
        let full = arc(center, 50.0, 1.0);
        assert!((*full.last().unwrap() - full[0]).length() < 1e-3);
    }
}

//! Sticker crop overlay. The drag is measured in source pixels so resizing
//! the dialog does not change the saved crop.

use cosmic::iced::{Length, Point, Rectangle, Size, Vector, mouse};
use cosmic::widget::{canvas, image};
use cosmic::{Renderer, Theme};
use cosmiczap_core::model::StickerDraft;

use crate::model::{Element, Message, edit};

pub(super) fn view(draft: &StickerDraft) -> Element<'_> {
    canvas(Crop {
        source: image::Handle::from_path(&draft.source),
        draft,
    })
    .width(Length::Fill)
    .height(220)
    .into()
}

struct Crop<'a> {
    source: image::Handle,
    draft: &'a StickerDraft,
}

impl Crop<'_> {
    fn picture(&self, size: Size) -> (Rectangle, f32) {
        let width = self.draft.width.max(1) as f32;
        let height = self.draft.height.max(1) as f32;
        let scale = (size.width / width).min(size.height / height);
        let picture = Size::new(width * scale, height * scale);
        (
            Rectangle::new(
                Point::new(
                    (size.width - picture.width) / 2.0,
                    (size.height - picture.height) / 2.0,
                ),
                picture,
            ),
            scale,
        )
    }
}

impl canvas::Program<Message, Theme, Renderer> for Crop<'_> {
    type State = Option<(Point, cosmiczap_core::model::StickerCrop)>;

    fn update(
        &self,
        state: &mut Self::State,
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        match event {
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let position = cursor.position_in(bounds)?;
                *state = Some((position, self.draft.crop));
                Some(canvas::Action::capture())
            }
            canvas::Event::Mouse(mouse::Event::CursorMoved { position }) => {
                let (start, initial) = (*state)?;
                let (_, scale) = self.picture(bounds.size());
                if scale <= 0.0 {
                    return None;
                }
                let delta = *position - bounds.position() - Vector::new(start.x, start.y);
                let next = initial.moved(
                    (delta.x / scale).round() as i64,
                    (delta.y / scale).round() as i64,
                    self.draft.width,
                    self.draft.height,
                );
                Some(
                    canvas::Action::publish(edit("move sticker crop", move |model| {
                        if let Some(draft) = &mut model.app.sticker_draft {
                            draft.crop = next.clamped(draft.width, draft.height);
                        }
                    }))
                    .and_capture(),
                )
            }
            canvas::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
                if state.take().is_some() =>
            {
                Some(canvas::Action::capture())
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        _: &Self::State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry<Renderer>> {
        let (picture, scale) = self.picture(bounds.size());
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        frame.draw_image(picture, &self.source);
        let crop = self.draft.crop;
        let size = crop.side as f32 * scale;
        let x = picture.x + crop.x as f32 * scale;
        let y = picture.y + crop.y as f32 * scale;
        let mut shade: cosmic::iced::Color = theme.cosmic().bg_color().into();
        shade.a = 0.7;
        for (left, top, width, height) in [
            (picture.x, picture.y, picture.width, y - picture.y),
            (
                picture.x,
                y + size,
                picture.width,
                picture.y + picture.height - y - size,
            ),
            (picture.x, y, x - picture.x, size),
            (x + size, y, picture.x + picture.width - x - size, size),
        ] {
            if width > 0.0 && height > 0.0 {
                frame.fill_rectangle(Point::new(left, top), Size::new(width, height), shade);
            }
        }
        let corner = Point::new(x, y);
        frame.stroke_rectangle(
            corner,
            Size::new(size, size),
            canvas::Stroke::default()
                .with_width(2.0)
                .with_color(theme.cosmic().accent_color().into()),
        );
        vec![frame.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        state: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if state.is_some() {
            mouse::Interaction::Grabbing
        } else if cursor.is_over(bounds) {
            mouse::Interaction::Grab
        } else {
            mouse::Interaction::default()
        }
    }
}

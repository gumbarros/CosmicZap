//! Edits staged pictures in source pixels, using the core renderer for marks.

use std::sync::Arc;

use cosmic::{
    Theme,
    iced::{
        Length, Point, Rectangle,
        keyboard::{Key, Modifiers, key::Named},
        mouse,
    },
    widget::{self as w, canvas},
};
use cosmiczap_core::{
    backend::picture_edit,
    image_preview::fit_size,
    model::{
        Action, CropEdge, Ink, PictureCrop, PictureEdit, PictureOrigin, PictureSource, PictureTool,
        Thickness, unturned_point,
    },
};

use crate::{
    look, menu,
    model::{Element, Message, Model, Task, edit, toggle},
};

const FRAME: &str = "picture-editor.preview";

fn change(
    name: &'static str,
    update: impl Fn(&mut PictureEdit) + Send + Sync + 'static,
) -> Message {
    edit(name, move |model| {
        if let Some(picture) = &mut model.app.picture_edit {
            update(picture);
        }
    })
}

pub fn view(model: &Model) -> Option<Element<'_>> {
    let picture = model.app.picture_edit.as_ref()?;
    let brush = model.app.picture_brush;
    let icon = |icon, label, message| look::icon_button(icon, model.tr(label), message);
    let controls = w::row::with_capacity(3)
        .push(icon(
            "window-close-symbolic",
            "Cancel (Esc)",
            Some(Action::CancelPictureEdit.into()),
        ))
        .push(w::space::horizontal().width(Length::Fill))
        .push(
            w::button::suggested(model.tr("Keep changes"))
                .on_press(Action::ApplyPictureEdit.into()),
        );
    let mut tools = w::row::with_capacity(6);
    for tool in PictureTool::ALL {
        let (symbol, label) = match tool {
            PictureTool::Crop => ("crop-symbolic", "Crop"),
            PictureTool::Pen => ("document-edit-symbolic", "Pen"),
            PictureTool::Highlighter => ("format-text-highlight-symbolic", "Highlighter"),
            PictureTool::Arrow => ("arrow-symbolic", "Arrow"),
            PictureTool::Rectangle => ("rectangle-symbolic", "Rectangle"),
            PictureTool::Pixelate => ("view-grid-symbolic", "Pixelate"),
        };
        let selected = brush.tool == tool;
        let button = w::button::icon(look::named(symbol))
            .name(model.tr(label))
            .class(if selected {
                cosmic::theme::Button::Suggested
            } else {
                cosmic::theme::Button::Icon
            })
            .on_press(edit("picture tool", move |model| {
                if let Some(picture) = &mut model.app.picture_edit {
                    picture.pick_tool(&mut model.app.picture_brush, tool);
                }
            }));
        tools = tools.push(w::tooltip(
            button,
            w::text::caption(model.tr(label)),
            w::tooltip::Position::Bottom,
        ));
    }
    let options = w::row::with_capacity(5)
        .push(icon(
            "edit-undo-symbolic",
            "Undo",
            (!picture.marks.is_empty()).then(|| change("undo picture mark", PictureEdit::undo)),
        ))
        .push(icon(
            "edit-redo-symbolic",
            "Redo",
            (!picture.undone.is_empty()).then(|| change("redo picture mark", PictureEdit::redo)),
        ))
        .push(icon(
            "object-rotate-left-symbolic",
            "Turn left",
            Some(transform(Some(false))),
        ))
        .push(icon(
            "object-rotate-right-symbolic",
            "Turn right",
            Some(transform(Some(true))),
        ))
        .push(w::button::standard(model.tr("Reset")).on_press(transform(None)));
    let mut column = w::column::with_capacity(5)
        .spacing(cosmic::theme::spacing().space_xxs)
        .push(controls)
        .push(tools)
        .push(
            canvas(Stage {
                target: picture.target,
                size: picture.displayed_size(),
                original: (picture.width, picture.height),
                crop: picture.crop,
                turns: picture.turns,
                tool: brush.tool,
                image: model.frames.get(FRAME).map(|frame| frame.handle.clone()),
            })
            .width(Length::Fill)
            .height(Length::Fill),
        );
    if brush.tool.inked() {
        let color = "picture-editor.ink";
        let thickness = "picture-editor.thickness";
        column = column.push(
            w::row::with_capacity(2)
                .push(menu::button(
                    model,
                    color,
                    w::button::standard(model.tr(ink_label(brush.ink))).on_press(toggle(color)),
                    || {
                        Ink::ALL
                            .into_iter()
                            .map(|ink| {
                                menu::choice(
                                    model.tr(ink_label(ink)),
                                    brush.ink == ink,
                                    edit("picture ink", move |model| {
                                        model.app.picture_brush.ink = ink;
                                        model.open.remove(color);
                                    }),
                                )
                            })
                            .collect()
                    },
                ))
                .push(menu::button(
                    model,
                    thickness,
                    w::button::standard(model.tr(thickness_label(brush.thickness)))
                        .on_press(toggle(thickness)),
                    || {
                        [Thickness::Thin, Thickness::Medium, Thickness::Thick]
                            .into_iter()
                            .map(|choice| {
                                menu::choice(
                                    model.tr(thickness_label(choice)),
                                    brush.thickness == choice,
                                    edit("picture line thickness", move |model| {
                                        model.app.picture_brush.thickness = choice;
                                        model.open.remove(thickness);
                                    }),
                                )
                            })
                            .collect()
                    },
                )),
        );
    }
    Some(
        column
            .push(options)
            .padding(cosmic::theme::spacing().space_xs)
            .height(Length::Fill)
            .into(),
    )
}

fn transform(turn: Option<bool>) -> Message {
    edit("transform picture", move |model| {
        if let Some(mut picture) = model.app.picture_edit.take() {
            picture.finish_mark();
            model.app.picture_edit = Some(match turn {
                Some(clockwise) => picture.turned(clockwise),
                None => picture.reset(),
            });
        }
    })
}

fn ink_label(ink: Ink) -> &'static str {
    match ink {
        Ink::Red => "Red",
        Ink::Yellow => "Yellow",
        Ink::Green => "Green",
        Ink::Blue => "Blue",
        Ink::Purple => "Purple",
        Ink::White => "White",
        Ink::Black => "Black",
    }
}

fn thickness_label(thickness: Thickness) -> &'static str {
    match thickness {
        Thickness::Thin => "Thin line",
        Thickness::Medium => "Medium line",
        Thickness::Thick => "Thick line",
    }
}

/// Draws the core's rendered pixels and keeps pointer coordinates in the
/// turned picture until the core maps each mark back to the original.
struct Stage {
    target: u64,
    size: (u32, u32),
    original: (u32, u32),
    crop: PictureCrop,
    turns: u8,
    tool: PictureTool,
    image: Option<w::image::Handle>,
}

#[derive(Clone, Copy)]
enum Drag {
    Crop {
        target: u64,
        start: Point,
        edge: CropEdge,
        crop: PictureCrop,
    },
    Mark {
        target: u64,
    },
}

impl Stage {
    fn picture(&self, bounds: Rectangle) -> Rectangle {
        let (width, height) = fit_size(
            self.size.0 as f32,
            self.size.1 as f32,
            bounds.width,
            bounds.height,
        );
        Rectangle {
            x: (bounds.width - width) / 2.0,
            y: (bounds.height - height) / 2.0,
            width,
            height,
        }
    }

    fn crop_rect(&self, picture: Rectangle) -> Rectangle {
        let scale = picture.width / self.size.0.max(1) as f32;
        Rectangle {
            x: picture.x + self.crop.x as f32 * scale,
            y: picture.y + self.crop.y as f32 * scale,
            width: self.crop.width as f32 * scale,
            height: self.crop.height as f32 * scale,
        }
    }

    fn source(&self, cursor: Point, picture: Rectangle) -> [f32; 2] {
        let scale = picture.width / self.size.0.max(1) as f32;
        unturned_point(
            [
                (cursor.x - picture.x) / scale,
                (cursor.y - picture.y) / scale,
            ],
            self.turns,
            self.original.0,
            self.original.1,
        )
    }
}

impl canvas::Program<Message, Theme, cosmic::Renderer> for Stage {
    type State = Option<Drag>;

    fn update(
        &self,
        state: &mut Self::State,
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let picture = self.picture(bounds);
        if picture.width <= 0.0 {
            return None;
        }
        let target = self.target;
        let local = cursor
            .position()
            .map(|p| Point::new(p.x - bounds.x, p.y - bounds.y));
        let message = match event {
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let at = local.filter(|at| picture.contains(*at))?;
                if self.tool == PictureTool::Crop {
                    let edge = edge(self.crop_rect(picture), at)?;
                    *state = Some(Drag::Crop {
                        target,
                        start: at,
                        edge,
                        crop: self.crop,
                    });
                    return Some(canvas::Action::capture());
                }
                *state = Some(Drag::Mark { target });
                let at = self.source(at, picture);
                edit("begin picture mark", move |model| {
                    if let Some(picture) = model
                        .app
                        .picture_edit
                        .as_mut()
                        .filter(|picture| picture.target == target)
                    {
                        picture.begin_mark(model.app.picture_brush, at);
                    }
                })
            }
            canvas::Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let at = local?;
                match state.as_ref().copied()? {
                    Drag::Crop {
                        target: active,
                        start,
                        edge,
                        crop,
                    } if active == target => {
                        let scale = picture.width / self.size.0.max(1) as f32;
                        let dx = ((at.x - start.x) / scale).round() as i64;
                        let dy = ((at.y - start.y) / scale).round() as i64;
                        change("move picture crop", move |picture| {
                            if picture.target == target {
                                let (width, height) = picture.displayed_size();
                                picture.crop = crop.drag(edge, dx, dy, width, height);
                            }
                        })
                    }
                    Drag::Mark { target: active } if active == target => {
                        let at = self.source(at, picture);
                        change("extend picture mark", move |picture| {
                            if picture.target == target {
                                picture.extend_mark(at, 1.0);
                            }
                        })
                    }
                    _ => return None,
                }
            }
            canvas::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if !matches!(state.take(),Some(Drag::Mark { target: active }) if active == target) {
                    return None;
                }
                let at = local.map(|at| self.source(at, picture));
                change("finish picture mark", move |picture| {
                    if picture.target == target {
                        if let Some(at) = at {
                            picture.extend_mark(at, 0.0);
                        }
                        picture.finish_mark();
                    }
                })
            }
            _ => return None,
        };
        Some(canvas::Action::publish(message).and_capture())
    }

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &cosmic::Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry<cosmic::Renderer>> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let picture = self.picture(bounds);
        if let Some(image) = &self.image {
            frame.draw_image(picture, image);
        }
        let crop = self.crop_rect(picture);
        let mut shade: cosmic::iced::Color = theme.cosmic().background(false).base.into();
        shade.a = 0.7;
        let point = |x, y| Point::new(x, y);
        let size = |width, height| cosmic::iced::Size::new(width, height);
        let right = crop.x + crop.width;
        let bottom = crop.y + crop.height;
        for (origin, size) in [
            (
                point(picture.x, picture.y),
                size(picture.width, crop.y - picture.y),
            ),
            (
                point(picture.x, bottom),
                size(picture.width, picture.y + picture.height - bottom),
            ),
            (
                point(picture.x, crop.y),
                size(crop.x - picture.x, crop.height),
            ),
            (
                point(right, crop.y),
                size(picture.x + picture.width - right, crop.height),
            ),
        ] {
            frame.fill_rectangle(origin, size, shade);
        }
        if self.tool == PictureTool::Crop {
            let accent: cosmic::iced::Color = theme.cosmic().accent_color().into();
            frame.stroke_rectangle(
                point(crop.x, crop.y),
                crop.size(),
                canvas::Stroke::default().with_color(accent).with_width(2.0),
            );
            for corner in [
                point(crop.x, crop.y),
                point(right, crop.y),
                point(crop.x, bottom),
                point(right, bottom),
            ] {
                frame.fill_rectangle(
                    point(corner.x - 3.0, corner.y - 3.0),
                    size(6.0, 6.0),
                    accent,
                );
            }
        }
        vec![frame.into_geometry()]
    }
}

fn edge(rect: Rectangle, at: Point) -> Option<CropEdge> {
    let horizontal = if (at.x - rect.x).abs() <= 8.0 {
        -1
    } else if (at.x - rect.x - rect.width).abs() <= 8.0 {
        1
    } else {
        0
    };
    let vertical = if (at.y - rect.y).abs() <= 8.0 {
        -1
    } else if (at.y - rect.y - rect.height).abs() <= 8.0 {
        1
    } else {
        0
    };
    if at.x < rect.x - 8.0
        || at.x > rect.x + rect.width + 8.0
        || at.y < rect.y - 8.0
        || at.y > rect.y + rect.height + 8.0
    {
        return None;
    }
    Some(match (horizontal, vertical) {
        (-1, -1) => CropEdge::TopLeft,
        (1, -1) => CropEdge::TopRight,
        (-1, 1) => CropEdge::BottomLeft,
        (1, 1) => CropEdge::BottomRight,
        (-1, _) => CropEdge::Left,
        (1, _) => CropEdge::Right,
        (_, -1) => CropEdge::Top,
        (_, 1) => CropEdge::Bottom,
        _ => CropEdge::Inside,
    })
}

pub fn key(model: &mut Model, key: &Key, modifiers: Modifiers) -> Option<Task> {
    match key.as_ref() {
        Key::Named(Named::Escape) => return None,
        Key::Named(Named::Enter) => {}
        Key::Character("z" | "Z") if modifiers.command() => {
            if let Some(picture) = model.app.picture_edit.as_mut() {
                if modifiers.shift() {
                    picture.redo();
                } else {
                    picture.undo();
                }
            }
        }
        _ => {}
    }
    Some(Task::none())
}

type Rendered = (u64, PictureOrigin);

/// Reuse the write path's mark rasterizer off the UI thread and keep only
/// the preview for the attachment currently being edited.
pub fn settle(model: &mut Model) -> Task {
    let key = cosmiczap_core::egui::Id::unique(FRAME);
    let Some(picture) = &model.app.picture_edit else {
        model.ctx.data_mut(|data| data.remove::<Rendered>(key));
        model.frames.remove(FRAME);
        return Task::none();
    };
    if picture.wants_blocks(model.app.picture_brush.tool) {
        model.ask(Action::SamplePicture);
        model.ctx.request_repaint();
    }
    let mut origin = picture.origin();
    let (width, height) = picture.displayed_size();
    origin.crop = PictureCrop::full(width, height);
    let rendered = (picture.target, origin);
    if model
        .ctx
        .data(|data| data.get_temp::<Rendered>(key))
        .as_ref()
        == Some(&rendered)
    {
        return Task::none();
    }
    model
        .ctx
        .data_mut(|data| data.insert_temp(key, rendered.clone()));
    let account = model.app.account().id.clone();
    Task::perform(
        async move {
            let origin = rendered.1.clone();
            let image = tokio::task::spawn_blocking(move || render(&origin))
                .await
                .ok()
                .flatten();
            (rendered, image)
        },
        move |(rendered, image)| {
            let account = account.clone();
            cosmic::Action::App(edit("keep rendered picture", move |model| {
                if model.app.account().id == account
                    && model
                        .ctx
                        .data(|data| data.get_temp::<Rendered>(key))
                        .as_ref()
                        == Some(&rendered)
                    && let Some(image) = &image
                {
                    model.keep_frame(FRAME, image);
                }
            }))
        },
    )
}

fn render(origin: &PictureOrigin) -> Option<Arc<cosmiczap_core::egui::ColorImage>> {
    let edited = match &origin.source {
        PictureSource::File(path) => picture_edit::edit(
            &match &origin.file {
                Some(file) => file.bytes.to_vec(),
                None => std::fs::read(path).ok()?,
            },
            origin.crop,
            origin.turns,
            &origin.marks,
        ),
        PictureSource::Pasted(bytes) => picture_edit::edit_pasted(
            bytes,
            origin.width,
            origin.height,
            origin.crop,
            origin.turns,
            &origin.marks,
        ),
    }
    .ok()?;
    let image = cosmiczap_core::bounded_image::decode_photo(&edited.bytes)
        .ok()?
        .thumbnail(1200, 1200)
        .into_rgba8();
    Some(Arc::new(
        cosmiczap_core::egui::ColorImage::from_rgba_unmultiplied(
            [image.width() as usize, image.height() as usize],
            image.as_raw(),
        ),
    ))
}

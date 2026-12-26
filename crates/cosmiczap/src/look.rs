//! Colours, sizes and the small widgets every view shares.

use std::path::Path;

use cosmic::iced::{Alignment, Background, Border, Color, Length, Shadow};
use cosmic::widget::{self, icon};
use cosmic::{Apply, Theme, theme};

use crate::model::{Element, Label, Message, Model};
use cosmiczap_core::model::Delivery;
use cosmiczap_core::settings::ThemeChoice;
use cosmiczap_core::theme::Palette;

pub fn color(value: cosmiczap_core::Color32) -> Color {
    let [r, g, b, a] = value.to_srgba_unmultiplied();
    Color::from_rgba8(r, g, b, f32::from(a) / 255.0)
}

/// The COSMIC theme for the person's appearance setting: the desktop's own
/// unless they chose dark, light, or a palette.
pub fn theme(model: &Model) -> Theme {
    let settings = &model.app.settings;
    if settings.custom_theme.is_some() || settings.theme == ThemeChoice::Messages {
        return from_palette(&model.app.palette);
    }
    match settings.theme {
        ThemeChoice::Dark => theme::system_dark(),
        ThemeChoice::Light => theme::system_light(),
        _ => theme::system_preference(),
    }
}

fn from_palette(palette: &Palette) -> Theme {
    use cosmic::cosmic_theme::ThemeBuilder;
    use cosmic::cosmic_theme::palette::{Srgb, Srgba};
    let rgb = |value| {
        let c = color(value);
        Srgb::new(c.r, c.g, c.b)
    };
    let rgba = |value| {
        let c = color(value);
        Srgba::new(c.r, c.g, c.b, 1.0)
    };
    let builder = if palette.dark {
        ThemeBuilder::dark()
    } else {
        ThemeBuilder::light()
    };
    let theme = builder
        .bg_color(rgba(palette.window))
        .primary_container_bg(rgba(palette.panel))
        .text_tint(rgb(palette.text))
        .accent(rgb(palette.accent))
        .destructive(rgb(palette.danger))
        .warning(rgb(palette.warning))
        .build();
    Theme::custom(std::sync::Arc::new(theme))
}

pub fn dim(theme: &Theme) -> Color {
    let mut color: Color = theme.current_container().on.into();
    color.a = 0.65;
    color
}

/// Secondary text: times, previews, hints.
pub fn hint<'a>(text: impl Into<Label<'a>> + 'a) -> widget::Text<'a, Theme> {
    widget::text::caption(text).class(theme::Text::Custom(|theme| {
        cosmic::iced::widget::text::Style {
            color: Some(dim(theme)),
            ..Default::default()
        }
    }))
}

pub fn accent_text<'a>(text: impl Into<Label<'a>> + 'a) -> widget::Text<'a, Theme> {
    widget::text::caption_heading(text).class(theme::Text::Accent)
}

/// A round profile picture, or the name's initials while there is none.
pub fn avatar<'a>(path: Option<&Path>, name: &str, size: f32) -> Element<'a> {
    if let Some(path) = path {
        return widget::image(widget::image::Handle::from_path(path))
            .width(size)
            .height(size)
            .content_fit(cosmic::iced::ContentFit::Cover)
            .border_radius([size / 2.0; 4])
            .into();
    }
    let hue = cosmiczap_core::util::hue(name);
    widget::text(cosmiczap_core::util::initials(name))
        .size(size * 0.38)
        .apply(widget::container)
        .center(Length::Fixed(size))
        .class(theme::Container::custom(move |theme| {
            let light = if theme.theme_type.is_dark() {
                0.38
            } else {
                0.72
            };
            cosmic::iced::widget::container::Style {
                background: Some(Background::Color(hsl(hue, 0.35, light))),
                text_color: Some(if theme.theme_type.is_dark() {
                    Color::WHITE
                } else {
                    Color::BLACK
                }),
                border: Border {
                    radius: (size / 2.0).into(),
                    ..Default::default()
                },
                ..Default::default()
            }
        }))
        .into()
}

fn hsl(hue: f32, saturation: f32, light: f32) -> Color {
    let hue = if hue > 1.0 { hue / 360.0 } else { hue };
    let part = |offset: f32| {
        let k = (offset + hue * 12.0) % 12.0;
        let a = saturation * light.min(1.0 - light);
        light - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    };
    Color::from_rgb(part(0.0), part(8.0), part(4.0))
}

/// A count in a pill, as on an unread chat.
pub fn badge<'a>(count: u32, quiet: bool) -> Element<'a> {
    let label = if count > 999 {
        "999+".to_owned()
    } else {
        count.to_string()
    };
    pill(widget::text::caption_heading(label), [1, 7], quiet)
}

/// A count small enough to sit on the corner of an icon without hiding it.
pub fn small_badge<'a>(count: u32) -> Element<'a> {
    let label = if count > 99 {
        "99+".to_owned()
    } else {
        count.to_string()
    };
    let label = widget::text::caption_heading(label)
        .size(9)
        .line_height(cosmic::iced::widget::text::LineHeight::Absolute(12.into()));
    pill(label, [0, 4], false)
}

fn pill<'a>(label: impl Into<Element<'a>>, padding: [u16; 2], quiet: bool) -> Element<'a> {
    widget::container(label)
        .padding(padding)
        .align_x(Alignment::Center)
        .class(theme::Container::custom(move |theme| {
            let cosmic = theme.cosmic();
            let (fill, text) = if quiet {
                (cosmic.palette.neutral_5.into(), Color::WHITE)
            } else {
                (
                    cosmic.accent_color().into(),
                    cosmic.on_accent_color().into(),
                )
            };
            cosmic::iced::widget::container::Style {
                background: Some(Background::Color(fill)),
                text_color: Some(text),
                border: Border {
                    radius: 10.0.into(),
                    ..Default::default()
                },
                ..Default::default()
            }
        }))
        .into()
}

/// An unread mark without a count.
pub fn dot<'a>(quiet: bool) -> Element<'a> {
    widget::space()
        .apply(widget::container)
        .width(10.0)
        .height(10.0)
        .class(theme::Container::custom(move |theme| {
            let cosmic = theme.cosmic();
            cosmic::iced::widget::container::Style {
                background: Some(Background::Color(if quiet {
                    cosmic.palette.neutral_5.into()
                } else {
                    cosmic.accent_color().into()
                })),
                border: Border {
                    radius: 5.0.into(),
                    ..Default::default()
                },
                ..Default::default()
            }
        }))
        .into()
}

/// How far a message we sent has come: a clock, one tick, two, or two in the
/// accent colour once read.
pub fn ticks<'a>(status: Delivery) -> Element<'a> {
    let (text, read) = match status {
        Delivery::Failed => return symbol("dialog-error-symbolic", 14),
        Delivery::Pending => return symbol("content-loading-symbolic", 14),
        Delivery::Sent => ("✓", false),
        Delivery::Delivered => ("✓✓", false),
        Delivery::Read | Delivery::Played => ("✓✓", true),
        _ => return widget::space().into(),
    };
    if read {
        accent_text(text).into()
    } else {
        hint(text).into()
    }
}

/// A picture held in memory, such as a thumbnail. The same bytes keep the same
/// handle, so a view drawn again does not decode them again.
pub fn picture(bytes: &[u8]) -> widget::image::Handle {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::hash::{Hash as _, Hasher as _};
    const MOST: usize = 512;
    thread_local! {
        static KEPT: RefCell<HashMap<u64, widget::image::Handle>> = RefCell::default();
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hasher);
    let key = hasher.finish();
    KEPT.with_borrow_mut(|kept| {
        if kept.len() >= MOST && !kept.contains_key(&key) {
            kept.clear();
        }
        kept.entry(key)
            .or_insert_with(|| {
                if cosmiczap_core::bounded_image::thumbnail_is_bounded(bytes) {
                    widget::image::Handle::from_bytes(bytes.to_vec())
                } else {
                    widget::image::Handle::from_rgba(1, 1, vec![0; 4])
                }
            })
            .clone()
    })
}

/// A block inside a bubble, such as a quote or a link's card: a faint fill
/// that a press answers, in place of the pill a plain button draws.
pub fn inset() -> theme::Button {
    let style = |strength: f32| {
        move |theme: &Theme| {
            let on: Color = theme.cosmic().primary(false).component.on.into();
            widget::button::Style {
                background: Some(Background::Color(Color { a: strength, ..on })),
                border_radius: theme.cosmic().corner_radii.radius_xs.into(),
                text_color: Some(on),
                icon_color: Some(on),
                ..Default::default()
            }
        }
    };
    let (rest, over, held) = (style(0.07), style(0.12), style(0.18));
    let idle = style(0.07);
    theme::Button::Custom {
        active: Box::new(move |_, theme| rest(theme)),
        disabled: Box::new(move |theme| idle(theme)),
        hovered: Box::new(move |_, theme| over(theme)),
        pressed: Box::new(move |_, theme| held(theme)),
    }
}

/// A thin bar in the accent colour, at the start of a quote.
pub fn accent_bar<'a>(height: f32) -> Element<'a> {
    widget::space()
        .apply(widget::container)
        .width(3.0)
        .height(height)
        .class(theme::Container::custom(|theme| {
            cosmic::iced::widget::container::Style {
                background: Some(Background::Color(theme.cosmic().accent_color().into())),
                border: Border {
                    radius: 2.0.into(),
                    ..Default::default()
                },
                ..Default::default()
            }
        }))
        .into()
}

/// The fill and shape of a message bubble.
pub fn bubble(own: bool, highlighted: bool) -> theme::Container<'static> {
    theme::Container::custom(move |theme| {
        let cosmic = theme.cosmic();
        let accent: Color = cosmic.accent_color().into();
        let base: Color = cosmic.primary(false).component.base.into();
        let mix = |a: Color, b: Color, share: f32| Color {
            r: a.r + (b.r - a.r) * share,
            g: a.g + (b.g - a.g) * share,
            b: a.b + (b.b - a.b) * share,
            a: 1.0,
        };
        let fill = match (own, highlighted) {
            (_, true) => mix(base, accent, 0.45),
            (true, _) => mix(base, accent, 0.22),
            (false, _) => base,
        };
        cosmic::iced::widget::container::Style {
            background: Some(Background::Color(fill)),
            text_color: Some(cosmic.primary(false).component.on.into()),
            icon_color: Some(cosmic.primary(false).component.on.into()),
            border: Border {
                radius: cosmic.corner_radii.radius_s.into(),
                ..Default::default()
            },
            shadow: Shadow::default(),
            ..Default::default()
        }
    })
}

const EMOJI: &str = "Noto Color Emoji";

/// Puts the colour emoji font ahead of the text fonts that hold a few emoji
/// of their own, or those few would be drawn in black and white. Runs before
/// any text is shaped.
pub fn prefer_colour_emoji() {
    use cosmic::iced::advanced::graphics::text::{
        cosmic_text::{self, Fallback, FontSystem, PlatformFallback},
        font_system,
    };
    #[derive(Debug)]
    struct EmojiFirst;
    impl Fallback for EmojiFirst {
        fn common_fallback(&self) -> &[&'static str] {
            &[
                "Noto Sans",
                EMOJI,
                "DejaVu Sans",
                "FreeSans",
                "Noto Sans Mono",
                "DejaVu Sans Mono",
                "FreeMono",
                "Noto Sans Symbols",
                "Noto Sans Symbols2",
            ]
        }
        fn forbidden_fallback(&self) -> &[&'static str] {
            PlatformFallback.forbidden_fallback()
        }
        fn script_fallback(&self, script: unicode_script::Script, locale: &str) -> &[&'static str] {
            PlatformFallback.script_fallback(script, locale)
        }
    }
    let Ok(mut system) = font_system().write() else {
        return;
    };
    let system = system.raw();
    let locale = system.locale().to_owned();
    let mut fonts = system.db().clone();
    // The shipped font knows the newest emoji, which the desktop's may not.
    let older: Vec<_> = fonts
        .faces()
        .filter(|face| face.families.iter().any(|(name, _)| name == EMOJI))
        .map(|face| face.id)
        .collect();
    for face in older {
        fonts.remove_face(face);
    }
    fonts.load_font_source(cosmic_text::fontdb::Source::Binary(std::sync::Arc::new(
        cosmiczap_core::emoji::BUNDLED,
    )));
    *system = FontSystem::new_with_locale_and_db_and_fallback(locale, fonts, EmojiFirst);
}

/// A symbolic icon: the desktop's own, or one shipped here where the COSMIC
/// theme has none, so it does not depend on what else is installed.
pub fn named(name: &'static str) -> icon::Handle {
    macro_rules! ours {
        ($file:literal) => {
            include_bytes!(concat!("../../../assets/icons/", $file, ".svg")).as_slice()
        };
    }
    let bytes: &'static [u8] = match name {
        "action-unavailable-symbolic" => ours!("ban"),
        "alarm-symbolic" => ours!("timer"),
        "avatar-default-symbolic" => ours!("contact"),
        "bullhorn-symbolic" | "notifications-symbolic" => ours!("bell"),
        "notifications-disabled-symbolic" => ours!("bell-off"),
        "call-incoming-symbolic" => ours!("phone-incoming"),
        "call-missed-symbolic" => ours!("phone-missed"),
        "call-outgoing-symbolic" => ours!("phone-outgoing"),
        "arrow-symbolic" => ours!("arrow-up-right"),
        "crop-symbolic" => ours!("crop"),
        "rectangle-symbolic" => ours!("square"),
        "camera-disabled-symbolic" => ours!("video-off"),
        "content-loading-symbolic" => ours!("circle-dashed"),
        "document-edit-symbolic" => ours!("pencil"),
        "edit-clear-all-symbolic" => ours!("eraser"),
        "emblem-unreadable-symbolic" => ours!("bell-off"),
        "face-smile-symbolic" => ours!("smile"),
        "format-text-highlight-symbolic" => ours!("highlighter"),
        "mail-reply-sender-symbolic" => ours!("reply"),
        "mail-forward-symbolic" => ours!("forward"),
        "mark-location-symbolic" => ours!("map-pin"),
        "network-offline-symbolic" => ours!("wifi-off"),
        "starred-symbolic" => ours!("star-fill"),
        "view-reveal-symbolic" => ours!("view-once"),
        "view-list-symbolic" => ours!("list-checks"),
        "view-paged-symbolic" => ours!("circle-dashed"),
        _ => return icon::from_name(name).handle(),
    };
    icon::from_svg_bytes(bytes).symbolic(true)
}

pub fn symbol<'a>(name: &'static str, size: u16) -> Element<'a> {
    icon::icon(named(name)).size(size).into()
}

/// A line one pixel wide between two panes.
pub fn edge<'a>() -> Element<'a> {
    widget::space()
        .apply(widget::container)
        .width(1.0)
        .height(Length::Fill)
        .class(theme::Container::custom(|theme| {
            cosmic::iced::widget::container::Style {
                background: Some(Background::Color(theme.current_container().divider.into())),
                ..Default::default()
            }
        }))
        .into()
}

/// The look of a whole row that can be pressed or selected.
pub fn row_class() -> theme::Button {
    theme::Button::ListItem([8.0; 4])
}

/// An icon button with the name a screen reader says, shown as a tooltip.
pub fn icon_button<'a>(
    name: &'static str,
    label: impl Into<Label<'a>>,
    press: impl Into<Option<Message>>,
) -> Element<'a> {
    let label = label.into();
    widget::tooltip(
        widget::button::icon(named(name))
            .on_press_maybe(press.into())
            .name(label.clone()),
        widget::text::caption(label),
        widget::tooltip::Position::Bottom,
    )
    .into()
}

/// An icon button that floats over other content, on a fill of its own.
pub fn raised_button<'a>(
    name: &'static str,
    label: impl Into<Label<'a>>,
    press: Message,
) -> Element<'a> {
    widget::button::icon(named(name))
        .class(theme::Button::Standard)
        .name(label.into())
        .on_press(press)
        .into()
}

/// A centred icon, title and line for a pane with nothing in it.
pub fn empty<'a>(
    name: &'static str,
    title: impl Into<Label<'a>> + 'a,
    line: impl Into<Label<'a>> + 'a,
) -> Element<'a> {
    widget::column::with_children(vec![
        symbol(name, 64),
        widget::text::title3(title).into(),
        widget::text::body(line).into(),
    ])
    .spacing(12)
    .align_x(Alignment::Center)
    .apply(widget::container)
    .center(Length::Fill)
    .into()
}

/// The clear button of a search field.
pub trait Clears {
    /// Offers to clear the field, only while it holds something.
    #[must_use]
    fn clears(self, text: &str, press: Message) -> Self;
}

impl Clears for widget::TextInput<'_, Message> {
    fn clears(self, text: &str, press: Message) -> Self {
        if text.is_empty() {
            self
        } else {
            self.on_clear(press)
        }
    }
}

#[cfg(test)]
mod emoji_tests {
    use cosmic::iced::advanced::graphics::text::{
        cosmic_text::{Attrs, Buffer, Metrics, Shaping},
        font_system,
    };

    /// Signs the text font has too, which it draws as text.
    const SIGNS: [char; 6] = ['‼', '⁉', '©', '®', '™', 'ℹ'];

    #[test]
    fn every_emoji_offered_has_a_picture() {
        super::prefer_colour_emoji();
        let mut system = font_system().write().unwrap();
        let system = system.raw();
        let mut missing = Vec::new();
        let mut buffer = Buffer::new(system, Metrics::new(16.0, 20.0));
        for emoji in cosmiczap_core::emoji::catalogue() {
            buffer.set_text(emoji.as_str(), &Attrs::new(), Shaping::Advanced, None);
            buffer.shape_until_scroll(system, false);
            let sign = emoji.as_str().starts_with(SIGNS);
            let drawn = buffer.layout_runs().all(|run| {
                run.glyphs.iter().all(|glyph| {
                    glyph.glyph_id != 0
                        && (sign
                            || system.db().face(glyph.font_id).is_some_and(|face| {
                                face.families.iter().any(|(name, _)| name == super::EMOJI)
                            }))
                })
            });
            if !drawn {
                missing.push(emoji.as_str());
            }
        }
        assert!(missing.is_empty(), "{}: {missing:?}", missing.len());
    }
}

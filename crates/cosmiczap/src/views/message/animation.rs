//! Inline animations share the core's bounded decoder and repaint clock.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use crate::model::{Element, Model, edit};
use cosmic::iced::widget::sensor;
use cosmiczap_core::{animation as decoder, egui};

/// At the decoder's maximum frame count, three entries match its texture budget.
const MAX_ANIMATIONS: usize = 3;
const PREFIX: &str = "message-animation:";

#[derive(Clone)]
struct Animation {
    chat: String,
    account: cosmiczap_core::model::AccountId,
    path: PathBuf,
    started: Instant,
    wake: Option<Instant>,
    active: bool,
    frames: Vec<(Arc<egui::ColorImage>, Duration)>,
}

type Animations = HashMap<String, Animation>;

fn scope() -> egui::Id {
    egui::Id::unique("cosmic-message-animations")
}

pub(super) fn name(model: &Model, message: &super::Message, kind: &str) -> String {
    format!(
        "{PREFIX}{}:{}:{}:{kind}",
        model.app.account().id,
        message.chat,
        message.id
    )
}

/// Only decoded frames for currently visible rows enter the model's image cache.
pub(super) fn visible<'a>(
    model: &Model,
    message: &super::Message,
    name: String,
    path: &Path,
    content: Element<'a>,
) -> Element<'a> {
    let show = edit("show message animation", {
        let name = name.clone();
        let chat = message.chat.clone();
        let account = model.app.account().id.clone();
        let path = path.to_owned();
        move |model| {
            if model.app.account().id != account {
                return;
            }
            model.ctx.data_mut(|data| {
                let animations = data.get_temp_mut_or_default::<Animations>(scope());
                if animations.len() >= MAX_ANIMATIONS
                    && let Some(oldest) = animations
                        .iter()
                        .min_by_key(|(_, animation)| animation.started)
                        .map(|(name, _)| name.clone())
                {
                    animations.remove(&oldest);
                }
                animations.insert(
                    name.clone(),
                    Animation {
                        chat: chat.clone(),
                        account: account.clone(),
                        path: path.clone(),
                        started: Instant::now(),
                        wake: Some(Instant::now()),
                        active: false,
                        frames: Vec::new(),
                    },
                );
            });
        }
    });
    let hide = edit("hide message animation", {
        let name = name.clone();
        move |model| {
            model.frames.remove(&name);
            model.ctx.data_mut(|data| {
                data.get_temp_mut_or_default::<Animations>(scope())
                    .remove(&name)
            });
        }
    });
    sensor(content)
        .key((name, path.to_owned()))
        .on_show(move |_| show.clone())
        .on_hide(hide)
        .into()
}

pub(super) fn settle(model: &mut Model) {
    let inbox = decoder::inbox_for(&model.ctx, scope());
    let deliveries = {
        let mut inbox = inbox.0.lock().unwrap_or_else(|poison| poison.into_inner());
        std::mem::take(&mut *inbox)
    };
    let mut frames = Vec::new();
    let now = Instant::now();
    let mut next = None;
    model.ctx.data_mut(|data| {
        let animations = data.get_temp_mut_or_default::<Animations>(scope());
        animations.retain(|_, animation| {
            animation.account == model.app.account().id
                && model.app.open_chat.as_ref() == Some(&animation.chat)
        });
        for (path, decoded, _) in deliveries {
            let decoded = decoded.map(|decoded| {
                decoded
                    .frames
                    .into_iter()
                    .map(|(frame, delay)| (Arc::new(frame), delay.max(Duration::from_millis(10))))
                    .collect::<Vec<_>>()
            });
            for animation in animations
                .values_mut()
                .filter(|animation| animation.path == path)
            {
                animation.active = false;
                animation.wake = None;
                animation.started = now;
                if let Some(decoded) = &decoded {
                    animation.frames.clone_from(decoded);
                }
            }
        }
        for (name, animation) in animations.iter_mut() {
            if animation.wake.is_some_and(|wake| wake <= now) && !animation.active {
                // Decoder startup obtains an inbox and waker through the context,
                // so carry the request outside egui's data lock.
                animation.active = true;
            }
            if let Some((frame, delay)) = animation.frame(now, model.focused) {
                frames.push((name.clone(), Arc::clone(frame)));
                if let Some(delay) = delay {
                    next = Some(next.map_or(delay, |pending: Duration| pending.min(delay)));
                }
            }
        }
    });
    let jobs: Vec<(String, PathBuf)> = model.ctx.data_mut(|data| {
        let animations = data.get_temp_mut_or_default::<Animations>(scope());
        model
            .frames
            .retain(|name, _| !name.starts_with(PREFIX) || animations.contains_key(name));
        animations
            .iter_mut()
            .filter_map(|(name, animation)| {
                let wake = animation.wake?;
                if animation.active && wake <= now {
                    animation.wake = None;
                    Some((name.clone(), animation.path.clone()))
                } else {
                    next = Some(next.map_or(wake.saturating_duration_since(now), |pending| {
                        pending.min(wake.saturating_duration_since(now))
                    }));
                    None
                }
            })
            .collect()
    });
    for (name, path) in jobs {
        if let decoder::Start::Busy = decoder::start_decode(&model.ctx, &inbox, &path, true) {
            let delay = Duration::from_millis(150);
            next = Some(next.map_or(delay, |pending| pending.min(delay)));
            model.ctx.data_mut(|data| {
                if let Some(animation) = data
                    .get_temp_mut_or_default::<Animations>(scope())
                    .get_mut(&name)
                {
                    animation.active = false;
                    animation.wake = Some(now + delay);
                }
            });
        }
    }
    for (name, frame) in frames {
        model.keep_frame(&name, &frame);
    }
    if let Some(delay) = next {
        model.ctx.request_repaint_after(delay);
    }
}

impl Animation {
    fn frame(
        &self,
        now: Instant,
        focused: bool,
    ) -> Option<(&Arc<egui::ColorImage>, Option<Duration>)> {
        let first = &self.frames.first()?.0;
        if !focused || self.frames.len() == 1 {
            return Some((first, None));
        }
        let total: Duration = self.frames.iter().map(|(_, delay)| *delay).sum();
        let mut position = Duration::from_nanos(
            (now.duration_since(self.started).as_nanos() % total.as_nanos()) as u64,
        );
        for (frame, delay) in &self.frames {
            if position < *delay {
                return Some((frame, Some(*delay - position)));
            }
            position -= *delay;
        }
        Some((first, None))
    }
}

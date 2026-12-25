//! Inline animations use the core decoder and the COSMIC window's wake channel.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use crate::model::{Element, Model, edit};
use cosmic::iced::widget::sensor;
use cosmiczap_core::{ColorImage, animation as decoder};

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
    frames: Vec<(Arc<ColorImage>, Duration)>,
}

#[derive(Default)]
pub(crate) struct Animations {
    entries: HashMap<String, Animation>,
    inbox: decoder::Inbox,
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
            let animations = &mut model.animations.entries;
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
                    frames: Vec::new(),
                },
            );
        }
    });
    let hide = edit("hide message animation", {
        let name = name.clone();
        move |model| {
            model.frames.remove(&name);
            model.animations.entries.remove(&name);
        }
    });
    sensor(content)
        .key((name, path.to_owned()))
        .on_show(move |_| show.clone())
        .on_hide(hide)
        .into()
}

pub(super) fn settle(model: &mut Model) {
    let inbox = &model.animations.inbox;
    let deliveries = {
        let mut inbox = inbox.0.lock().unwrap_or_else(|poison| poison.into_inner());
        std::mem::take(&mut *inbox)
    };
    let mut frames = Vec::new();
    let now = Instant::now();
    let mut next = None;
    let animations = &mut model.animations.entries;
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
            animation.wake = None;
            animation.started = now;
            if let Some(decoded) = &decoded {
                animation.frames.clone_from(decoded);
            }
        }
    }
    model
        .frames
        .retain(|name, _| !name.starts_with(PREFIX) || animations.contains_key(name));
    for (name, animation) in animations.iter_mut() {
        if let Some(due) = animation.wake {
            if due <= now {
                let wake = model.wake.clone();
                animation.wake =
                    match decoder::start_decode_with(inbox, &animation.path, true, move || {
                        let _ = wake.send(Duration::ZERO);
                    }) {
                        decoder::Start::Busy => Some(now + Duration::from_millis(150)),
                        decoder::Start::Started | decoder::Start::Failed => None,
                    };
            }
            if let Some(due) = animation.wake {
                let delay = due.saturating_duration_since(now);
                next = Some(next.map_or(delay, |pending: Duration| pending.min(delay)));
            }
        }
        if let Some((frame, delay)) = animation.frame(now, model.focused) {
            frames.push((name.clone(), Arc::clone(frame)));
            if let Some(delay) = delay {
                next = Some(next.map_or(delay, |pending| pending.min(delay)));
            }
        }
    }
    for (name, frame) in frames {
        model.keep_frame(&name, &frame);
    }
    if let Some(delay) = next {
        let _ = model.wake.send(delay);
    }
}

impl Animation {
    fn frame(&self, now: Instant, focused: bool) -> Option<(&Arc<ColorImage>, Option<Duration>)> {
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

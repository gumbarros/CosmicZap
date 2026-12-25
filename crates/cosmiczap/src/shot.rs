//! Saves the demo window as a picture, to check views without a person.

use std::path::{Path, PathBuf};
use std::time::Duration;

use cosmic::iced::window;

use crate::model::{Task, edit};

pub fn take(id: window::Id, path: PathBuf, delay: Duration) -> Task {
    cosmic::iced::Task::future(async move {
        tokio::time::sleep(delay).await;
    })
    .discard()
    .chain(window::screenshot(id).map(move |shot| {
        let done = save(&path, &shot);
        if let Err(error) = done {
            eprintln!("could not save the screenshot: {error}");
        }
        cosmic::Action::App(edit("shot", |model| {
            model.app.actions.push(cosmiczap_core::model::Action::Quit)
        }))
    }))
}

fn save(path: &Path, shot: &window::Screenshot) -> anyhow::Result<()> {
    cosmiczap_core::bounded_image::save_png(path, shot.size.width, shot.size.height, &shot.rgba)
}

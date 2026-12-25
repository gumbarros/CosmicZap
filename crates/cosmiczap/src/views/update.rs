//! Progress and explicit restart for a verified update.

use cosmic::iced::Length;
use cosmic::widget;
use cosmiczap_core::model::Action;
use cosmiczap_core::updates::DownloadState;

use crate::look;
use crate::model::{Element, Message, Model};

pub fn dialog(model: &Model) -> Option<Element<'_>> {
    let app = &model.app;
    if !app.show_update {
        return None;
    }
    let release = app.update.as_ref()?;
    let mut body = widget::column::with_capacity(5)
        .spacing(cosmic::theme::spacing().space_s)
        .push(look::hint(format!(
            "{} → {}",
            env!("CARGO_PKG_VERSION"),
            release.version
        )));
    let mut link = "Release notes";
    let mut action = None;
    match &app.update_download {
        DownloadState::Downloading { received, total } => {
            let checking = *total > 0 && received == total;
            let label = model.tr(if checking {
                "Checking download…"
            } else {
                "Downloading update…"
            });
            if *total == 0 {
                body = body.push(super::login::busy(label));
            } else {
                body = body
                    .push(widget::text::body(label))
                    .push(widget::progress_bar::determinate_linear(
                        *received as f32 / *total as f32,
                    ))
                    .push(look::hint(
                        model
                            .tr("{received} of {total} MB")
                            .replace(
                                "{received}",
                                &format!("{:.1}", *received as f64 / 1_000_000.0),
                            )
                            .replace("{total}", &format!("{:.1}", *total as f64 / 1_000_000.0)),
                    ));
            }
        }
        DownloadState::Ready(_) => {
            body = body.push(widget::text::heading(model.tr("Ready to install")))
                .push(widget::text::body(model.tr("Finish any unsent messages or recordings before restarting. CosmicZap will briefly disconnect, then reconnect automatically.")));
            action = Some(("Restart to update", Action::InstallUpdate));
        }
        DownloadState::Installing => {
            body = body.push(super::login::busy(model.tr("Preparing to restart…")))
        }
        _ => {
            let failed = if let DownloadState::Failed(error) = &app.update_download {
                body = body.push(widget::text::body(readable(model, error)));
                true
            } else {
                false
            };
            match &app.update_support {
                None => body = body.push(look::symbol("emblem-synchronizing-symbolic", 16)),
                Some(Err(reason)) => {
                    body = body.push(widget::text::body(readable(model, reason)));
                    link = "Download from GitHub";
                }
                Some(Ok(_)) => {
                    action = Some((
                        if failed {
                            "Retry download"
                        } else {
                            "Download update"
                        },
                        Action::DownloadUpdate,
                    ))
                }
            }
        }
    }
    body = body.push(
        widget::button::link(model.tr(link))
            .on_press(Message::Do(Action::OpenUrl(release.url.clone()))),
    );
    if let Some((label, action)) = action {
        body = body.push(widget::button::suggested(model.tr(label)).on_press(Message::Do(action)));
    }
    Some(
        widget::dialog()
            .title(model.tr("Update CosmicZap"))
            .width(Length::Fill)
            .max_width(420)
            .control(widget::scrollable(body).height(Length::Shrink))
            .secondary_action(
                widget::button::standard(model.tr("Close update"))
                    .on_press(Message::Do(Action::CloseUpdate)),
            )
            .into(),
    )
}

fn readable(model: &Model, text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    if ["<html", "<!doctype", "<script"]
        .iter()
        .any(|marker| lower.contains(marker))
    {
        model.tr("The update server answered with an error page. Try again later.")
    } else {
        text.trim().to_owned()
    }
}

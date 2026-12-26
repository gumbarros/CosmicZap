//! Community labels shared by conversation and list views.
use crate::Color32;
use crate::app::App;
use crate::i18n::gettext;
use crate::model::Chat;

/// Accent tint for Announcements badges (emerald/teal).
pub const ANNOUNCEMENTS_COLOR: Color32 = Color32::from_rgb(20, 184, 166);

/// Accent tint for Community badges on chat cards (cyan-indigo).
pub const COMMUNITY_COLOR: Color32 = Color32::from_rgb(56, 189, 248);

/// Returns the community or Announcements badge to display on a chat card, if any.
pub fn chat_badge(app: &App, chat: &Chat) -> Option<(String, Color32)> {
    if !chat.is_group() {
        return None;
    }
    if app.is_community_announcements(chat) {
        Some((
            gettext(app.locale, "Announcements").into_owned(),
            ANNOUNCEMENTS_COLOR,
        ))
    } else {
        app.community_of_chat(chat)
            .map(|community| (community.name.clone(), COMMUNITY_COLOR))
    }
}

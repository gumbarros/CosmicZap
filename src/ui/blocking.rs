//! Actions shown where a conversation can be blocked or unblocked.
use crate::app::App;
use crate::i18n::gettext;
use crate::model::{Action, Dialog};

pub fn label(app: &App, chat: &str) -> std::borrow::Cow<'static, str> {
    if app.blocklist.contains(chat) {
        gettext(app.locale, "Unblock contact")
    } else {
        gettext(app.locale, "Block contact")
    }
}

pub fn confirm(chat: &str, blocked: bool, from_list: bool) -> Action {
    Action::ShowDialog(Dialog::ConfirmBlock {
        chat: chat.into(),
        blocked,
        from_list,
    })
}

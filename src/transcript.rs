//! WhatsApp-style text for copying whole messages.

pub(crate) struct Row {
    pub header: String,
    pub body: String,
    pub marker: Option<String>,
    pub reactions: String,
    pub quote: Option<String>,
}

impl Row {
    pub fn into_line(self) -> String {
        let mut line = self.header;
        if let Some(quote) = self.quote {
            line.push_str(&quote);
            line.push(' ');
        }
        if let Some(marker) = self.marker {
            line.push_str(&marker);
            if !self.body.is_empty() {
                line.push(' ');
            }
        }
        line.push_str(&self.body);
        line.push_str(&self.reactions);
        line
    }
}

#[cfg(test)]
mod tests {
    use super::Row;

    #[test]
    fn a_copied_message_keeps_its_reply_attachment_and_reactions() {
        let row = Row {
            header: "[22:41, 8/18/2026] Ada: ".into(),
            body: "From the park".into(),
            marker: Some("[photo]".into()),
            reactions: " (❤️ Grace)".into(),
            quote: Some("(replying to Grace: \"How was your walk?\")".into()),
        };
        assert_eq!(
            row.into_line(),
            "[22:41, 8/18/2026] Ada: (replying to Grace: \"How was your walk?\") [photo] From the park (❤️ Grace)"
        );
    }

    #[test]
    fn an_attachment_without_a_caption_gets_no_trailing_space() {
        let row = Row {
            header: "[22:41, 8/18/2026] Ada: ".into(),
            body: String::new(),
            marker: Some("[photo]".into()),
            reactions: String::new(),
            quote: None,
        };
        assert_eq!(row.into_line(), "[22:41, 8/18/2026] Ada: [photo]");
    }
}

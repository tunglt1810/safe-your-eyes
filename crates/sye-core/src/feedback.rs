use serde::Serialize;

pub const FEEDBACK_URL: &str = "https://safe-your-eyes-feedback.tunglt.workers.dev/feedback";
pub const MAX_FEEDBACK_MESSAGE_CHARS: usize = 2000;
pub const MAX_FEEDBACK_CONTACT_CHARS: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Feedback {
    pub message: String,
    pub contact: Option<String>,
    pub app_version: &'static str,
    pub os: &'static str,
    pub arch: &'static str,
    pub locale: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedbackError {
    RateLimited,
    Rejected,
    Failed,
}

#[must_use]
pub fn is_valid_feedback(message: &str, contact: &str) -> bool {
    let message_chars = message.trim().chars().count();
    (1..=MAX_FEEDBACK_MESSAGE_CHARS).contains(&message_chars)
        && contact.trim().chars().count() <= MAX_FEEDBACK_CONTACT_CHARS
}

impl Feedback {
    #[must_use]
    pub fn new(
        message: &str,
        contact: &str,
        app_version: &'static str,
        locale: &'static str,
    ) -> Option<Self> {
        if !is_valid_feedback(message, contact) {
            return None;
        }
        let contact = contact.trim();
        Some(Self {
            message: message.trim().to_owned(),
            contact: (!contact.is_empty()).then(|| contact.to_owned()),
            app_version,
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
            locale,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_empty_and_too_long_input() {
        assert!(Feedback::new(" \n ", "", "1.0.0", "en").is_none());
        assert!(
            Feedback::new(
                &"ắ".repeat(MAX_FEEDBACK_MESSAGE_CHARS + 1),
                "",
                "1.0.0",
                "en"
            )
            .is_none()
        );
        assert!(
            Feedback::new(
                "ok",
                &"a".repeat(MAX_FEEDBACK_CONTACT_CHARS + 1),
                "1.0.0",
                "en"
            )
            .is_none()
        );
        assert!(is_valid_feedback(
            &"ắ".repeat(MAX_FEEDBACK_MESSAGE_CHARS),
            ""
        ));
    }

    #[test]
    fn trims_input_and_omits_blank_contact() {
        let feedback = Feedback::new("  hello\nworld ", "  ", "1.0.0", "vi");
        assert_eq!(
            feedback,
            Some(Feedback {
                message: "hello\nworld".to_owned(),
                contact: None,
                app_version: "1.0.0",
                os: std::env::consts::OS,
                arch: std::env::consts::ARCH,
                locale: "vi",
            })
        );
    }
}

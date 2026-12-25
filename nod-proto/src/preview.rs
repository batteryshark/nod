use serde::{Deserialize, Serialize};

use crate::Request;

const PREVIEW_TITLE_LIMIT: usize = 200;
const PREVIEW_BODY_LIMIT: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationPreview {
    pub title: String,
    pub body: String,
    pub allow_image: bool,
}

/// One preview policy for remote push and local OS notifications. Redaction
/// removes content fallbacks and attachments, while preserving issuer-provided safe overrides.
pub fn notification_preview(request: &Request) -> NotificationPreview {
    let hints = &request.notification;
    let title = hints
        .title
        .as_deref()
        .filter(|value| !value.trim().is_empty());
    let body = hints
        .body
        .as_deref()
        .filter(|value| !value.trim().is_empty());
    let title = title.unwrap_or(if hints.redact { "Nod" } else { &request.title });
    let body = body.unwrap_or_else(|| {
        if hints.redact {
            "Open Nod to review this request."
        } else if !request.summary.trim().is_empty() {
            &request.summary
        } else if !request.body_markdown.trim().is_empty() {
            &request.body_markdown
        } else {
            "Open Nod to review this request."
        }
    });
    NotificationPreview {
        title: plain(title, PREVIEW_TITLE_LIMIT),
        body: plain(body, PREVIEW_BODY_LIMIT),
        allow_image: !hints.redact,
    }
}

/// Characters nobody can see, or that turn the text around them, are spelled
/// out as on the card itself (`plain` in client/app/web/markdown.js). Those that
/// are part of an emoji stay, except in the flags of England, Scotland and Wales:
/// those use tag characters, which can also carry text. A cut shows as "…".
fn plain(text: &str, limit: usize) -> String {
    let all: Vec<char> = text.trim().chars().collect();
    let at = |i: usize| all.get(i).copied().unwrap_or(' ');
    let selects = |c: char| matches!(c, '\u{FE0E}' | '\u{FE0F}');
    let mut shown = String::new();
    for (i, &c) in all.iter().enumerate() {
        let (last, next) = (at(i.wrapping_sub(1)), at(i + 1));
        let in_emoji = if selects(c) {
            emoji(last)
                || next == '\u{20E3}' && (last.is_ascii_digit() || matches!(last, '#' | '*'))
        } else {
            c == '\u{200D}'
                && emoji(next)
                && (emoji(last) || selects(last) && emoji(at(i.wrapping_sub(2))))
        };
        if unseen(c) && !in_emoji {
            shown.push_str(&format!("‹U+{:04X}›", c as u32));
        } else {
            shown.push(c);
        }
    }
    if shown.chars().count() > limit {
        shown = shown.chars().take(limit - 1).chain(['…']).collect();
    }
    shown
}

/// Unicode's control, format, line and paragraph separator and default-ignorable
/// characters, and the blank Braille pattern.
#[rustfmt::skip]
fn unseen(c: char) -> bool {
    c.is_control() && !matches!(c, '\t' | '\n' | '\r') || matches!(c as u32,
        0xAD | 0x34F | 0x600..=0x605 | 0x61C | 0x6DD | 0x70F | 0x890..=0x891 | 0x8E2 | 0x115F..=0x1160
        | 0x17B4..=0x17B5 | 0x180B..=0x180F | 0x200B..=0x200F | 0x2028..=0x202E | 0x2060..=0x206F | 0x2800
        | 0x3164 | 0xFE00..=0xFE0F | 0xFEFF | 0xFFA0 | 0xFFF0..=0xFFFB | 0x110BD | 0x110CD | 0x13430..=0x1343F
        | 0x1BCA0..=0x1BCA3 | 0x1D173..=0x1D17A | 0xE0000..=0xE0FFF)
}

/// The blocks emoji are in, which is close enough to tell what a joiner joins.
#[rustfmt::skip]
fn emoji(c: char) -> bool {
    matches!(c as u32, 0xA9 | 0xAE | 0x203C | 0x2049 | 0x2122 | 0x2139 | 0x2190..=0x27FF | 0x2900..=0x2BFF
        | 0x3030 | 0x303D | 0x3297 | 0x3299 | 0x1F000..=0x1FAFF)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> Request {
        serde_json::from_value(serde_json::json!({
            "id": "r", "request_id": "r", "channel_id": "c", "title": "Private title",
            "summary": "Private summary", "status": "pending", "options": [],
            "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z"
        }))
        .unwrap()
    }

    #[test]
    fn redaction_never_falls_back_to_request_content_or_images() {
        let mut request = request();
        request.notification.redact = true;
        assert_eq!(
            notification_preview(&request),
            NotificationPreview {
                title: "Nod".into(),
                body: "Open Nod to review this request.".into(),
                allow_image: false,
            }
        );
    }

    #[test]
    fn explicit_safe_preview_overrides_survive_redaction() {
        let mut request = request();
        request.notification.redact = true;
        request.notification.title = Some("Review needed".into());
        request.notification.body = Some("An action is waiting".into());
        assert_eq!(notification_preview(&request).body, "An action is waiting");
    }

    #[test]
    fn title_only_requests_have_a_nonempty_body() {
        let mut request = request();
        request.summary.clear();
        assert!(!notification_preview(&request).body.is_empty());
    }

    #[test]
    fn preview_limits_count_characters_without_breaking_utf8() {
        let mut request = request();
        request.summary = "🔔".repeat(600);
        assert_eq!(
            notification_preview(&request).body.chars().count(),
            PREVIEW_BODY_LIMIT
        );
    }

    #[test]
    fn hidden_characters_are_spelled_out_and_emoji_stay_whole() {
        let mut request = request();
        for (sent, shown) in [
            ("safe\u{202E}txt.exe", "safe‹U+202E›txt.exe"),
            ("a\u{200B}b\u{2800}c\u{AD}d", "a‹U+200B›b‹U+2800›c‹U+00AD›d"),
            ("x\u{E0041}y\0z\u{2066}", "x‹U+E0041›y‹U+0000›z‹U+2066›"),
            ("one\ntwo\tthree", "one\ntwo\tthree"),
            ("👩‍💻 ❤️ 🏳️‍🌈 👍🏿 1️⃣ é", "👩‍💻 ❤️ 🏳️‍🌈 👍🏿 1️⃣ é"),
            (
                "a\u{200D}b 1\u{FE0F} 👍\u{200D}",
                "a‹U+200D›b 1‹U+FE0F› 👍‹U+200D›",
            ),
        ] {
            request.title = sent.into();
            request.summary = sent.into();
            let preview = notification_preview(&request);
            assert_eq!((&*preview.title, &*preview.body), (shown, shown));
            // The sender's own wording for the alert is no different.
            request.notification.title = Some(sent.into());
            assert_eq!(notification_preview(&request).title, shown);
            request.notification.title = None;
        }
    }

    #[test]
    fn a_cut_shows() {
        let mut request = request();
        for (sent, whole) in [("x".repeat(500), true), ("x".repeat(501), false)] {
            request.summary = sent;
            let body = notification_preview(&request).body;
            assert_eq!(body.chars().count(), PREVIEW_BODY_LIMIT);
            assert_eq!(!body.ends_with('…'), whole);
        }
        // Spelling out makes text longer, so it comes before the cut.
        request.title = "\u{202E}".repeat(200);
        let title = notification_preview(&request).title;
        assert_eq!(title.chars().count(), PREVIEW_TITLE_LIMIT);
        assert!(title.ends_with('…'));
    }
}

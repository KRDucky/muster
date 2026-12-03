//! Which reactions are allowed: exactly one emoji.
//!
//! An emoji here is one pictographic character, optionally followed by a
//! presentation selector or skin tone, with further pictographs joined by
//! zero-width joiners (families, professions); a keycap (`1️⃣`); a flag of two
//! regional indicators; or a tag-sequence flag (`🏴󠁧󠁢󠁥󠁮󠁧󠁿`). Plain text, several
//! emoji side by side and stray joiners are refused, so reactions cannot be
//! used to write words. Custom community emotes come with Backend 07.

/// Longest reaction, in code points (the longest family and tag-flag
/// sequences fit).
pub(super) const MAX_CHARS: usize = 16;

const ZWJ: char = '\u{200D}';
const CANCEL_TAG: char = '\u{E007F}';

/// Whether `emoji` is exactly one emoji.
pub(super) fn is_single(emoji: &str) -> bool {
    let chars: Vec<char> = emoji.chars().collect();
    if chars.is_empty() || chars.len() > MAX_CHARS {
        return false;
    }
    match chars[0] {
        '0'..='9' | '#' | '*' => {
            return matches!(&chars[1..], ['\u{20E3}'] | ['\u{FE0F}', '\u{20E3}']);
        }
        first if is_regional_indicator(first) => {
            return chars.len() == 2 && is_regional_indicator(chars[1]);
        }
        _ => {}
    }
    let mut need_base = true;
    let mut in_tags = false;
    for &c in &chars {
        if in_tags {
            if !is_tag(c) {
                return false;
            }
        } else if need_base {
            if !is_pictographic(c) {
                return false;
            }
            need_base = false;
        } else if c == ZWJ {
            need_base = true;
        } else if is_tag(c) {
            in_tags = true;
        } else if !is_modifier(c) {
            return false;
        }
    }
    !need_base && (!in_tags || chars.last() == Some(&CANCEL_TAG))
}

fn is_regional_indicator(c: char) -> bool {
    ('\u{1F1E6}'..='\u{1F1FF}').contains(&c)
}

fn is_skin_tone(c: char) -> bool {
    ('\u{1F3FB}'..='\u{1F3FF}').contains(&c)
}

/// Presentation selectors and skin tones, which follow a pictograph.
fn is_modifier(c: char) -> bool {
    matches!(c, '\u{FE0E}' | '\u{FE0F}') || is_skin_tone(c)
}

fn is_tag(c: char) -> bool {
    ('\u{E0020}'..='\u{E007F}').contains(&c)
}

/// Characters that are, or can be shown as, an emoji on their own.
fn is_pictographic(c: char) -> bool {
    if is_regional_indicator(c) || is_skin_tone(c) {
        return false;
    }
    matches!(
        c,
        '\u{00A9}'
            | '\u{00AE}'
            | '\u{203C}'
            | '\u{2049}'
            | '\u{2122}'
            | '\u{2139}'
            | '\u{2194}'..='\u{2199}'
            | '\u{21A9}'..='\u{21AA}'
            | '\u{231A}'..='\u{231B}'
            | '\u{2328}'
            | '\u{23CF}'
            | '\u{23E9}'..='\u{23F3}'
            | '\u{23F8}'..='\u{23FA}'
            | '\u{24C2}'
            | '\u{25AA}'..='\u{25AB}'
            | '\u{25B6}'
            | '\u{25C0}'
            | '\u{25FB}'..='\u{25FE}'
            | '\u{2600}'..='\u{27BF}'
            | '\u{2934}'..='\u{2935}'
            | '\u{2B05}'..='\u{2B07}'
            | '\u{2B1B}'..='\u{2B1C}'
            | '\u{2B50}'
            | '\u{2B55}'
            | '\u{3030}'
            | '\u{303D}'
            | '\u{3297}'
            | '\u{3299}'
            | '\u{1F000}'..='\u{1FAFF}'
    )
}

#[cfg(test)]
mod tests {
    use super::is_single;

    #[test]
    fn accepts_one_emoji() {
        for emoji in [
            "🔥",
            "✓",
            "❤️",
            "👍🏽",
            "👨‍👩‍👧‍👦",
            "🧑🏿‍🚀",
            "🏳️‍🌈",
            "1️⃣",
            "#⃣",
            "🇺🇸",
            "🏴\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}",
            "©",
        ] {
            assert!(is_single(emoji), "{emoji:?} should be accepted");
        }
    }

    #[test]
    fn refuses_text_and_several_emoji() {
        for text in [
            "",
            "o7",
            "a",
            "1",
            "🔥🔥",
            "👍 ",
            " 👍",
            "🔥\u{200D}",
            "\u{200D}🔥",
            "\u{FE0F}",
            "🏽",
            "🇺",
            "🇺🇸🇺",
            "1⃣2",
            "🏴\u{E0067}\u{E0062}",
            "🏴\u{E0067}🔥\u{E007F}",
            "🔥\u{0301}",
            "ok👍",
        ] {
            assert!(!is_single(text), "{text:?} should be refused");
        }
        // Joined sequences longer than any real emoji.
        let long = format!("👍{}", "\u{200D}👍".repeat(8));
        assert!(!is_single(&long));
        assert!(is_single(&format!("👍{}", "\u{200D}👍".repeat(7))));
    }
}

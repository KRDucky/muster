//! Rules for public instance metadata: the fields an administrator sets in
//! the instance settings and an instance publishes in `/.well-known/muster`.
//! The instance settings API and the discovery indexer both check them here,
//! so an indexer accepts exactly what an instance can publish.

use std::collections::HashSet;

/// Accepted `registration` values in a manifest: `registration::Policy` on
/// the wire, plus `closed`, which servers built before the closed policy was
/// removed (2026-12-13) publish. Those servers can keep running for as long as
/// their operators like, so `closed` stays accepted with no cutoff.
pub const REGISTRATION_POLICIES: [&str; 4] = ["closed", "invite", "application", "open"];

fn has_control_chars(value: &str, allow_newlines: bool) -> bool {
    value
        .chars()
        .any(|c| c.is_control() && !(allow_newlines && matches!(c, '\n' | '\r' | '\t')))
}

/// 1 to `max` characters on one line, without control characters. The rule
/// for every display name: instances, communities, roles.
pub fn single_line_ok(value: &str, max: usize) -> bool {
    (1..=max).contains(&value.chars().count()) && !has_control_chars(value, false)
}

/// 1 to 80 characters, no control characters.
pub fn name_ok(name: &str) -> bool {
    single_line_ok(name, 80)
}

/// Recruitment modes a community can publish; `closed` is never published.
pub const RECRUITING: [&str; 2] = ["application", "open"];

/// A community tag: 1 to 4 uppercase letters or digits.
pub fn tag_ok(tag: &str) -> bool {
    (1..=4).contains(&tag.len())
        && tag
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

/// A lowercase colour like `#3a7bd5`.
pub fn color_ok(color: &str) -> bool {
    color.len() == 7
        && color.starts_with('#')
        && color[1..]
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// At most `max` characters; line breaks and tabs allowed, other control
/// characters not.
pub fn multi_line_ok(value: &str, max: usize) -> bool {
    value.chars().count() <= max && !has_control_chars(value, true)
}

/// At most 500 characters; line breaks and tabs allowed.
pub fn description_ok(description: &str) -> bool {
    multi_line_ok(description, 500)
}

/// A language tag like `en` or `pt-BR`.
pub fn language_ok(language: &str) -> bool {
    fn is_language(value: &str) -> bool {
        (2..=3).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_lowercase())
    }
    match language.split_once('-') {
        None => is_language(language),
        Some((language, region)) => {
            is_language(language)
                && region.len() == 2
                && region.bytes().all(|b| b.is_ascii_uppercase())
        }
    }
}

/// At most 10 distinct tags of 1 to 24 lowercase letters, digits or dashes.
pub fn tags_ok(tags: &[String]) -> bool {
    let mut seen = HashSet::new();
    tags.len() <= 10
        && tags.iter().all(|tag| {
            (1..=24).contains(&tag.len())
                && tag
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                && seen.insert(tag.as_str())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(values: &[&str]) -> Vec<String> {
        values.iter().map(|tag| (*tag).to_owned()).collect()
    }

    #[test]
    fn field_rules() {
        assert!(name_ok("Heresy Gaming"));
        assert!(!name_ok(""));
        assert!(!name_ok(&"x".repeat(81)));
        assert!(!name_ok("line\nbreak"));
        assert!(description_ok("two\nlines"));
        assert!(!description_ok("bell\u{7}"));
        assert!(!description_ok(&"x".repeat(501)));
        assert!(
            tag_ok("HGN") && tag_ok("A1") && !tag_ok("hgn") && !tag_ok("") && !tag_ok("TOOLONG")
        );
        assert!(color_ok("#3a7bd5") && !color_ok("#3A7BD5") && !color_ok("3a7bd5f"));
        assert!(single_line_ok("Officer", 40) && !single_line_ok(&"x".repeat(41), 40));
        assert!(language_ok("en") && language_ok("pt-BR") && language_ok("fil"));
        assert!(!language_ok("EN") && !language_ok("pt-br") && !language_ok("e"));
        assert!(tags_ok(&tags(&["fps", "eu-west", "18plus"])));
        assert!(!tags_ok(&tags(&["fps", "fps"])));
        assert!(!tags_ok(&tags(&["Upper"])));
        assert!(!tags_ok(&tags(&[""])));
        assert!(!tags_ok(&tags(&["a"; 11])));
    }
}

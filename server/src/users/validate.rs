//! Account field rules shared by every route that creates or edits an account.
//! Problems use the camelCase request field names, ready for `ApiError::validation`.

pub type Problems = Vec<(&'static str, &'static str)>;

/// Usernames keep the case they were chosen in, but are unique ignoring it
/// (and found ignoring it: sign-in, mentions).
pub fn username_problem(username: &str) -> Option<&'static str> {
    let valid = (3..=32).contains(&username.len())
        && username
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_');
    (!valid).then_some("Must be 3 to 32 letters, digits or underscores")
}

pub fn profile_problems(display_name: &str, email: Option<&str>) -> Problems {
    let mut problems = Vec::new();
    if !(1..=80).contains(&display_name.trim().chars().count()) {
        problems.push(("displayName", "Must be 1 to 80 characters"));
    }
    if email.is_some_and(|value| {
        !(3..=254).contains(&value.len())
            || !value.contains('@')
            || value.chars().any(char::is_whitespace)
    }) {
        problems.push(("email", "Must be a valid email address"));
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_field_rules() {
        assert!(username_problem("valid_name_1").is_none());
        assert!(username_problem("KRDucky_7").is_none());
        for bad in ["ab", "Ünïcode", "has space", "dash-ed", &"x".repeat(33)] {
            assert!(username_problem(bad).is_some(), "{bad}");
        }
        assert!(profile_problems("Name", Some("a@b.c")).is_empty());
        assert_eq!(profile_problems(" ", None)[0].0, "displayName");
        assert_eq!(profile_problems("Name", Some("nope"))[0].0, "email");
    }
}

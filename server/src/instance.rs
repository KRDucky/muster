//! Instance settings: the identity shown to clients and the opt-in public
//! manifest that discovery indexers read (Backend 10).
//!
//! Settings live in the one-row `instance_settings` table. The registration
//! policy shares that row but is managed by `registration`.

use axum::{
    Router,
    extract::State,
    http::{HeaderValue, header},
    response::{IntoResponse, Response},
    routing::get,
};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ApiResult, Json},
    audit,
    auth::InstanceAdmin,
    registration,
};

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/admin/instance",
            get(get_settings).put(put_settings),
        )
        .route("/.well-known/muster", get(manifest))
}

/// The public part of the settings, shown to every client before sign-in.
#[derive(Debug, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Identity {
    pub name: String,
    pub description: String,
    pub accent_color: Option<String>,
}

pub async fn identity(db: &PgPool) -> Result<Identity, sqlx::Error> {
    sqlx::query_as("SELECT name, description, accent_color FROM instance_settings")
        .fetch_one(db)
        .await
}

#[derive(Debug, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    name: String,
    description: String,
    accent_color: Option<String>,
    language: String,
    tags: Vec<String>,
    /// Publish `/.well-known/muster` for discovery indexers.
    public_listing: bool,
    /// Include the number of active accounts in that manifest.
    show_member_count: bool,
}

fn has_control_chars(value: &str, allow_newlines: bool) -> bool {
    value
        .chars()
        .any(|c| c.is_control() && !(allow_newlines && (c == '\n' || c == '\r' || c == '\t')))
}

/// Normalizes the settings in place and returns any problems, keyed by
/// request field name.
fn validate(settings: &mut Settings) -> Vec<(&'static str, &'static str)> {
    let mut problems = Vec::new();
    settings.name = settings.name.trim().to_owned();
    settings.description = settings.description.trim().to_owned();
    settings.accent_color = settings
        .accent_color
        .as_deref()
        .map(|color| color.trim().to_ascii_lowercase())
        .filter(|color| !color.is_empty());
    settings.language = settings.language.trim().to_owned();
    settings.tags = settings
        .tags
        .iter()
        .map(|tag| tag.trim().to_ascii_lowercase())
        .collect();

    if !(1..=80).contains(&settings.name.chars().count())
        || has_control_chars(&settings.name, false)
    {
        problems.push((
            "name",
            "Must be 1 to 80 characters without control characters",
        ));
    }
    if settings.description.chars().count() > 500 || has_control_chars(&settings.description, true)
    {
        problems.push(("description", "Must be at most 500 characters"));
    }
    if settings.accent_color.as_deref().is_some_and(|color| {
        color.len() != 7
            || !color.starts_with('#')
            || !color[1..].bytes().all(|b| b.is_ascii_hexdigit())
    }) {
        problems.push(("accentColor", "Must be a colour like #3a7bd5"));
    }
    let language_ok = match settings.language.split_once('-') {
        None => is_language(&settings.language),
        Some((language, region)) => {
            is_language(language)
                && region.len() == 2
                && region.bytes().all(|b| b.is_ascii_uppercase())
        }
    };
    if !language_ok {
        problems.push(("language", "Must be a language tag like en or pt-BR"));
    }
    let mut seen = std::collections::HashSet::new();
    if settings.tags.len() > 10
        || settings.tags.iter().any(|tag| {
            !(1..=24).contains(&tag.len())
                || !tag
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                || !seen.insert(tag.clone())
        })
    {
        problems.push((
            "tags",
            "At most 10 distinct tags of 1 to 24 letters, digits or dashes",
        ));
    }
    problems
}

fn is_language(value: &str) -> bool {
    (2..=3).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_lowercase())
}

const SETTINGS_QUERY: &str = "SELECT name, description, accent_color, language, tags,
    public_listing, show_member_count FROM instance_settings";

async fn get_settings(
    State(state): State<AppState>,
    _: InstanceAdmin,
) -> ApiResult<Json<Settings>> {
    Ok(Json(
        sqlx::query_as(SETTINGS_QUERY).fetch_one(&state.db).await?,
    ))
}

/// Replaces every setting at once; send the whole object back.
async fn put_settings(
    State(state): State<AppState>,
    InstanceAdmin(actor): InstanceAdmin,
    Json(mut input): Json<Settings>,
) -> ApiResult<Json<Settings>> {
    let problems = validate(&mut input);
    if !problems.is_empty() {
        return Err(ApiError::validation(problems));
    }
    let mut tx = state.db.begin().await?;
    sqlx::query(
        "UPDATE instance_settings SET name = $1, description = $2, accent_color = $3,
         language = $4, tags = $5, public_listing = $6, show_member_count = $7,
         updated_at = now()",
    )
    .bind(&input.name)
    .bind(&input.description)
    .bind(&input.accent_color)
    .bind(&input.language)
    .bind(&input.tags)
    .bind(input.public_listing)
    .bind(input.show_member_count)
    .execute(&mut *tx)
    .await?;
    audit::record(
        &mut tx,
        actor,
        state.instance_id,
        "instance.settings.update",
    )
    .await?;
    tx.commit().await?;
    Ok(Json(input))
}

/// What a discovery indexer may publish about this instance. Contains only
/// what an administrator chose to make public; never accounts or content.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    software: &'static str,
    version: &'static str,
    instance_id: Uuid,
    name: String,
    description: String,
    language: String,
    tags: Vec<String>,
    registration: registration::Policy,
    #[serde(skip_serializing_if = "Option::is_none")]
    member_count: Option<i64>,
    /// Where clients read the full capability document.
    capabilities: &'static str,
}

/// `GET /.well-known/muster`: `404` unless the instance opted in to listing.
async fn manifest(State(state): State<AppState>) -> ApiResult<Response> {
    let settings: Settings = sqlx::query_as(SETTINGS_QUERY).fetch_one(&state.db).await?;
    if !settings.public_listing {
        return Err(ApiError::not_found());
    }
    let member_count = if settings.show_member_count {
        Some(
            sqlx::query_scalar("SELECT count(*) FROM users WHERE status = 'active'")
                .fetch_one(&state.db)
                .await?,
        )
    } else {
        None
    };
    let manifest = Manifest {
        software: "muster",
        version: env!("CARGO_PKG_VERSION"),
        instance_id: state.instance_id,
        name: settings.name,
        description: settings.description,
        language: settings.language,
        tags: settings.tags,
        registration: registration::policy(&state.db).await?,
        member_count,
        capabilities: "/api/capabilities",
    };
    let mut response = Json(manifest).into_response();
    // Public and identical for everyone, so caches and indexers may keep it briefly.
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=300"),
    );
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> Settings {
        Settings {
            name: "  Heresy  ".into(),
            description: "Line one\nLine two".into(),
            accent_color: Some(" #3A7BD5 ".into()),
            language: "pt-BR".into(),
            tags: vec![" Arma3 ".into(), "milsim".into()],
            public_listing: true,
            show_member_count: false,
        }
    }

    #[test]
    fn valid_settings_are_normalized() {
        let mut valid = settings();
        assert!(validate(&mut valid).is_empty());
        assert_eq!(valid.name, "Heresy");
        assert_eq!(valid.accent_color.as_deref(), Some("#3a7bd5"));
        assert_eq!(valid.tags, ["arma3", "milsim"]);
        let mut blank_colour = Settings {
            accent_color: Some("  ".into()),
            ..settings()
        };
        assert!(validate(&mut blank_colour).is_empty());
        assert_eq!(blank_colour.accent_color, None);
    }

    #[test]
    fn invalid_settings_name_their_fields() {
        let mut invalid = Settings {
            name: "bad\u{7}name".into(),
            description: "x".repeat(501),
            accent_color: Some("blue".into()),
            language: "english".into(),
            tags: vec!["dup".into(), "dup".into()],
            ..settings()
        };
        let fields: Vec<_> = validate(&mut invalid)
            .into_iter()
            .map(|(field, _)| field)
            .collect();
        assert_eq!(
            fields,
            ["name", "description", "accentColor", "language", "tags"]
        );
        for language in ["EN", "en-us", "e", "en-USA"] {
            let mut bad = Settings {
                language: language.into(),
                ..settings()
            };
            assert_eq!(validate(&mut bad)[0].0, "language", "{language}");
        }
    }
}

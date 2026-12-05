//! Forms (Backend 08): the one form a `form` or `application` channel holds
//! (`FormDefinition` in the client), and members' responses.
//!
//! Who may do what (Weft decision "Backend 08 forms: engineering
//! defaults"): whoever can view the channel reads the form and keeps one
//! response, which they may update; `channels.manage` edits the form and
//! reads every response. In application channels responses wait for review:
//! `channels.manage` approves or denies them, which is recorded only, and a
//! decided response can no longer be changed. Answers are checked against
//! the form on the server; each bad answer is named in `fields` as
//! `answers.<field id>`.

use axum::{
    Router,
    extract::State,
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, types::Json as Jsonb};
use std::collections::{BTreeMap, HashSet};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Page, PageQuery, Path, Query},
    auth::Authenticated,
    communities,
    documents::Space,
    metadata,
    permissions::{Need, Permission},
};

const FORM_CHANNELS: &[&str] = &["form", "application"];
const MAX_TITLE: usize = 200;
const MAX_DESCRIPTION: usize = 2000;
const MAX_FIELDS: usize = 20;
const MAX_FIELD_ID: usize = 40;
const MAX_LABEL: usize = 200;
const MAX_HELP: usize = 300;
const MAX_OPTIONS: usize = 20;
const MAX_OPTION: usize = 100;
/// Longest answer to a `text` field, and to a `textarea` field.
const MAX_TEXT: usize = 200;
const MAX_TEXTAREA: usize = 4000;
const KINDS: &[&str] = &["text", "textarea", "choice"];

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/channels/{id}/form", get(show).put(save))
        .route(
            "/api/v1/channels/{id}/form/responses",
            get(responses).post(respond),
        )
        .route("/api/v1/form-responses/{id}/approve", post(approve))
        .route("/api/v1/form-responses/{id}/deny", post(deny))
}

/// `FormField` in `app/src/types/models.ts`.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Field {
    /// Unique in the form: lowercase letters, digits, `-` and `_`.
    id: String,
    label: String,
    /// `text` (one line), `textarea` or `choice`.
    kind: String,
    #[serde(default)]
    required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    help: Option<String>,
    /// The choices of a `choice` field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    options: Option<Vec<String>>,
    /// Fewest characters a `text` or `textarea` answer may have.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    min_length: Option<u32>,
}

/// `FormDefinition` in the client, with the caller's response.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Form {
    /// The channel.
    id: Uuid,
    channel_id: Uuid,
    title: String,
    description: String,
    /// `application` or `form`, as the channel's type.
    kind: String,
    fields: Vec<Field>,
    /// The caller's answers, or `null` before they respond.
    my_response: Option<BTreeMap<String, String>>,
    /// `submitted`, `pending`, `approved` or `denied`; `null` before they respond.
    my_status: Option<String>,
    response_count: i64,
    #[serde(with = "time::serde::rfc3339")]
    updated_at: OffsetDateTime,
}

/// `404` if the channel has no form yet. With `share`, holds the form so it
/// cannot change while a response is checked against it.
async fn load(
    conn: &mut PgConnection,
    space: &Space,
    viewer: Uuid,
    share: bool,
) -> ApiResult<Form> {
    let query = if share {
        "SELECT title, description, fields, updated_at FROM forms WHERE channel_id = $1 FOR SHARE"
    } else {
        "SELECT title, description, fields, updated_at FROM forms WHERE channel_id = $1"
    };
    let (title, description, Jsonb(fields), updated_at): (
        String,
        String,
        Jsonb<Vec<Field>>,
        OffsetDateTime,
    ) = sqlx::query_as(query)
        .bind(space.channel)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let mine: Option<(Jsonb<BTreeMap<String, String>>, String)> = sqlx::query_as(
        "SELECT answers, status FROM form_responses WHERE channel_id = $1 AND user_id = $2",
    )
    .bind(space.channel)
    .bind(viewer)
    .fetch_optional(&mut *conn)
    .await?;
    let response_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM form_responses WHERE channel_id = $1")
            .bind(space.channel)
            .fetch_one(&mut *conn)
            .await?;
    let (my_response, my_status) = match mine {
        Some((Jsonb(answers), status)) => (Some(answers), Some(status)),
        None => (None, None),
    };
    Ok(Form {
        id: space.channel,
        channel_id: space.channel,
        title,
        description,
        kind: space.kind.clone(),
        fields,
        my_response,
        my_status,
        response_count,
        updated_at,
    })
}

/// `GET /api/v1/channels/{id}/form` (can view): `404` until a form is saved.
async fn show(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Form>> {
    let mut tx = state.db.begin().await?;
    let space = Space::open(&mut tx, id, session.user_id, Need::View, FORM_CHANNELS).await?;
    let form = load(&mut tx, &space, session.user_id, false).await?;
    tx.commit().await?;
    Ok(Json(form))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FormInput {
    title: String,
    #[serde(default)]
    description: String,
    fields: Vec<Field>,
}

fn id_ok(id: &str) -> bool {
    (1..=MAX_FIELD_ID).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

/// Trims what the form shows and names every problem, as `fields[i].<name>`.
fn check_form(input: &mut FormInput) -> Vec<(String, &'static str)> {
    input.title = input.title.trim().to_owned();
    let mut problems = Vec::new();
    if !metadata::single_line_ok(&input.title, MAX_TITLE) {
        problems.push((
            "title".to_owned(),
            "1 to 200 characters on one line, without control characters",
        ));
    }
    if !metadata::multi_line_ok(&input.description, MAX_DESCRIPTION) {
        problems.push((
            "description".to_owned(),
            "At most 2000 characters, without control characters",
        ));
    }
    if !(1..=MAX_FIELDS).contains(&input.fields.len()) {
        problems.push(("fields".to_owned(), "1 to 20 fields"));
    }
    let mut ids = HashSet::new();
    for (index, field) in input.fields.iter_mut().enumerate() {
        let at = |name: &str| format!("fields[{index}].{name}");
        field.label = field.label.trim().to_owned();
        if !id_ok(&field.id) {
            problems.push((at("id"), "1 to 40 lowercase letters, digits, - or _"));
        } else if !ids.insert(field.id.clone()) {
            problems.push((at("id"), "Already used by another field"));
        }
        if !metadata::single_line_ok(&field.label, MAX_LABEL) {
            problems.push((at("label"), "1 to 200 characters on one line"));
        }
        if !KINDS.contains(&field.kind.as_str()) {
            problems.push((at("kind"), "text, textarea or choice"));
        }
        if field
            .help
            .as_deref()
            .is_some_and(|help| !metadata::multi_line_ok(help, MAX_HELP))
        {
            problems.push((at("help"), "At most 300 characters"));
        }
        if field.kind == "choice" {
            let options: Vec<String> = field
                .options
                .iter()
                .flatten()
                .map(|option| option.trim().to_owned())
                .collect();
            let distinct: HashSet<&String> = options.iter().collect();
            if !(2..=MAX_OPTIONS).contains(&options.len())
                || distinct.len() != options.len()
                || !options
                    .iter()
                    .all(|option| metadata::single_line_ok(option, MAX_OPTION))
            {
                problems.push((
                    at("options"),
                    "2 to 20 different options of 1 to 100 characters",
                ));
            }
            field.options = Some(options);
            if field.min_length.is_some() {
                problems.push((at("minLength"), "Only for text and textarea fields"));
            }
        } else {
            if field.options.is_some() {
                problems.push((at("options"), "Only for choice fields"));
            }
            let longest = if field.kind == "text" {
                MAX_TEXT
            } else {
                MAX_TEXTAREA
            };
            if field.min_length.is_some_and(|min| min as usize > longest) {
                problems.push((at("minLength"), "At most the longest answer allowed"));
            }
        }
    }
    problems
}

/// `PUT /api/v1/channels/{id}/form` `{ title, description, fields }`
/// (`channels.manage`): creates or replaces the form. Existing responses
/// keep the fields they answered.
async fn save(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(mut input): Json<FormInput>,
) -> ApiResult<Json<Form>> {
    let problems = check_form(&mut input);
    if !problems.is_empty() {
        return Err(ApiError::validation(problems));
    }
    let mut tx = state.db.begin().await?;
    let space = Space::open(
        &mut tx,
        id,
        session.user_id,
        Need::Permission(Permission::ChannelsManage),
        FORM_CHANNELS,
    )
    .await?;
    space.ensure_open(&mut tx).await?;
    sqlx::query(
        "INSERT INTO forms (channel_id, title, description, fields) VALUES ($1, $2, $3, $4)
         ON CONFLICT (channel_id) DO UPDATE SET title = EXCLUDED.title,
             description = EXCLUDED.description, fields = EXCLUDED.fields, updated_at = now()",
    )
    .bind(id)
    .bind(&input.title)
    .bind(&input.description)
    .bind(Jsonb(&input.fields))
    .execute(&mut *tx)
    .await?;
    let form = load(&mut tx, &space, session.user_id, false).await?;
    tx.commit().await?;
    Ok(Json(form))
}

/// Checks `answers` against `fields`: the trimmed, non-empty answers to
/// keep, or every problem as `answers.<field id>`.
fn check_answers(
    fields: &[Field],
    answers: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, String>, Vec<(String, &'static str)>> {
    let mut problems = Vec::new();
    for key in answers.keys() {
        if !fields.iter().any(|field| &field.id == key) {
            problems.push((format!("answers.{key}"), "No such field"));
        }
    }
    let mut kept = BTreeMap::new();
    for field in fields {
        let at = format!("answers.{}", field.id);
        let answer = answers
            .get(&field.id)
            .map(|answer| answer.trim())
            .unwrap_or("");
        if answer.is_empty() {
            if field.required {
                problems.push((at, "Required"));
            }
            continue;
        }
        let ok = match field.kind.as_str() {
            "choice" => field
                .options
                .iter()
                .flatten()
                .any(|option| option == answer),
            kind => {
                let fits = if kind == "text" {
                    metadata::single_line_ok(answer, MAX_TEXT)
                } else {
                    metadata::multi_line_ok(answer, MAX_TEXTAREA)
                };
                fits && answer.chars().count() >= field.min_length.unwrap_or(0) as usize
            }
        };
        if ok {
            kept.insert(field.id.clone(), answer.to_owned());
        } else {
            problems.push((
                at,
                match field.kind.as_str() {
                    "choice" => "One of the field's options",
                    "text" => "Too short or too long for this field, or not one line",
                    _ => "Too short or too long for this field",
                },
            ));
        }
    }
    if problems.is_empty() {
        Ok(kept)
    } else {
        Err(problems)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Answers {
    answers: BTreeMap<String, String>,
}

/// `POST /api/v1/channels/{id}/form/responses` `{ answers }` (can view):
/// saves the caller's response, replacing an earlier one. In application
/// channels it waits for review (`pending`); `409` once decided.
async fn respond(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<Answers>,
) -> ApiResult<Json<Form>> {
    let mut tx = state.db.begin().await?;
    let space = Space::open(&mut tx, id, session.user_id, Need::Active, FORM_CHANNELS).await?;
    space.ensure_open(&mut tx).await?;
    let form = load(&mut tx, &space, session.user_id, true).await?;
    let current: Option<String> = sqlx::query_scalar(
        "SELECT status FROM form_responses WHERE channel_id = $1 AND user_id = $2 FOR UPDATE",
    )
    .bind(id)
    .bind(session.user_id)
    .fetch_optional(&mut *tx)
    .await?;
    if current
        .as_deref()
        .is_some_and(|status| matches!(status, "approved" | "denied"))
    {
        return Err(ApiError::conflict("Your application was already decided"));
    }
    let answers = check_answers(&form.fields, &input.answers).map_err(ApiError::validation)?;
    let status = if space.kind == "application" {
        "pending"
    } else {
        "submitted"
    };
    sqlx::query(
        "INSERT INTO form_responses (id, channel_id, user_id, fields, answers, status)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (channel_id, user_id) DO UPDATE SET fields = EXCLUDED.fields,
             answers = EXCLUDED.answers, updated_at = now()",
    )
    .bind(Uuid::now_v7())
    .bind(id)
    .bind(session.user_id)
    .bind(Jsonb(&form.fields))
    .bind(Jsonb(&answers))
    .bind(status)
    .execute(&mut *tx)
    .await?;
    let form = load(&mut tx, &space, session.user_id, false).await?;
    tx.commit().await?;
    Ok(Json(form))
}

/// A response, as reviewers see it.
#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct Response {
    id: Uuid,
    channel_id: Uuid,
    user_id: Uuid,
    /// The fields as they were when answered.
    fields: Jsonb<Vec<Field>>,
    answers: Jsonb<BTreeMap<String, String>>,
    status: String,
    reviewer_id: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339::option")]
    reviewed_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    updated_at: OffsetDateTime,
}

macro_rules! response_columns {
    () => {
        "id, channel_id, user_id, fields, answers, status, reviewer_id, reviewed_at, created_at,
         updated_at"
    };
}

/// `GET /api/v1/channels/{id}/form/responses?cursor&limit`
/// (`channels.manage`): oldest first.
async fn responses(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Query(page): Query<PageQuery>,
) -> ApiResult<Json<Page<Response>>> {
    let after = page
        .cursor
        .as_deref()
        .map(|cursor| {
            cursor
                .parse::<Uuid>()
                .map_err(|_| ApiError::validation([("cursor", "Invalid cursor")]))
        })
        .transpose()?;
    let mut tx = state.db.begin().await?;
    Space::open(
        &mut tx,
        id,
        session.user_id,
        Need::Permission(Permission::ChannelsManage),
        FORM_CHANNELS,
    )
    .await?;
    let rows: Vec<Response> = sqlx::query_as(concat!(
        "SELECT ",
        response_columns!(),
        " FROM form_responses WHERE channel_id = $1 AND ($2::uuid IS NULL OR id > $2)
          ORDER BY id LIMIT $3"
    ))
    .bind(id)
    .bind(after)
    .bind(page.fetch_limit())
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(Page::from_rows(rows, &page, |row| row.id.to_string())))
}

/// Approves or denies pending application response `id`:
/// `channels.manage`; `409` unless pending, which only responses in
/// application channels are.
/// Recorded in the community audit log.
async fn decide(state: AppState, user: Uuid, id: Uuid, approve: bool) -> ApiResult<Json<Response>> {
    let channel: Uuid = sqlx::query_scalar("SELECT channel_id FROM form_responses WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let mut tx = state.db.begin().await?;
    let space = Space::open(
        &mut tx,
        channel,
        user,
        Need::Permission(Permission::ChannelsManage),
        FORM_CHANNELS,
    )
    .await?;
    space.ensure_open(&mut tx).await?;
    let status: String =
        sqlx::query_scalar("SELECT status FROM form_responses WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(ApiError::not_found)?;
    if status != "pending" {
        return Err(ApiError::conflict("This response was already decided"));
    }
    let (status, action) = if approve {
        ("approved", "form.approve")
    } else {
        ("denied", "form.deny")
    };
    let response: Response = sqlx::query_as(concat!(
        "UPDATE form_responses SET status = $2, reviewer_id = $3, reviewed_at = now(),
             updated_at = now()
         WHERE id = $1 RETURNING ",
        response_columns!()
    ))
    .bind(id)
    .bind(status)
    .bind(user)
    .fetch_one(&mut *tx)
    .await?;
    communities::record(
        &mut tx,
        space.membership.community_id,
        user,
        action,
        Some(id),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(response))
}

/// `POST /api/v1/form-responses/{id}/approve`.
async fn approve(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Response>> {
    decide(state, session.user_id, id, true).await
}

/// `POST /api/v1/form-responses/{id}/deny`.
async fn deny(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Response>> {
    decide(state, session.user_id, id, false).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(id: &str, kind: &str) -> Field {
        Field {
            id: id.to_owned(),
            label: "Label".to_owned(),
            kind: kind.to_owned(),
            required: false,
            help: None,
            options: (kind == "choice").then(|| vec!["Yes".to_owned(), "No".to_owned()]),
            min_length: None,
        }
    }

    #[test]
    fn answers_are_trimmed_and_blank_ones_dropped() {
        let fields = [field("name", "text"), field("about", "textarea")];
        let answers = BTreeMap::from([
            ("name".to_owned(), "  Kestrel ".to_owned()),
            ("about".to_owned(), "   ".to_owned()),
        ]);
        assert_eq!(
            check_answers(&fields, &answers).unwrap(),
            BTreeMap::from([("name".to_owned(), "Kestrel".to_owned())])
        );
    }

    #[test]
    fn answers_name_each_problem() {
        let mut name = field("name", "text");
        name.required = true;
        let mut why = field("why", "textarea");
        why.min_length = Some(10);
        let fields = [name, why, field("mic", "choice")];
        let answers = BTreeMap::from([
            ("why".to_owned(), "short".to_owned()),
            ("mic".to_owned(), "Maybe".to_owned()),
            ("extra".to_owned(), "x".to_owned()),
        ]);
        let problems: Vec<String> = check_answers(&fields, &answers)
            .unwrap_err()
            .into_iter()
            .map(|(key, _)| key)
            .collect();
        assert_eq!(
            problems,
            [
                "answers.extra",
                "answers.name",
                "answers.why",
                "answers.mic"
            ]
        );
    }

    #[test]
    fn text_answers_are_one_line() {
        let fields = [field("name", "text"), field("about", "textarea")];
        let answers = BTreeMap::from([("about".to_owned(), "two\nlines".to_owned())]);
        assert!(check_answers(&fields, &answers).is_ok());
        let answers = BTreeMap::from([("name".to_owned(), "two\nlines".to_owned())]);
        assert!(check_answers(&fields, &answers).is_err());
    }
}

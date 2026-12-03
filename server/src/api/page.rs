//! Cursor pagination: `?cursor=<opaque>&limit=<1..=100>` in,
//! `{ "items": [...], "nextCursor": "..." | null }` out.
//!
//! Cursors are opaque to clients and only valid for the endpoint that issued
//! them. Each endpoint uses keyset pagination over a stable, indexed ordering,
//! so pages never skip or repeat rows when new rows arrive.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{ApiError, ApiResult};

const DEFAULT_LIMIT: u32 = 50;
const MAX_LIMIT: u32 = 100;

#[derive(Debug, Default, Deserialize)]
pub struct PageQuery {
    pub cursor: Option<String>,
    pub limit: Option<u32>,
}

impl PageQuery {
    /// Requested page size, clamped to `1..=MAX_LIMIT`.
    pub fn limit(&self) -> u32 {
        self.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT)
    }

    /// Rows to fetch: one more than the page size, to learn whether another page exists.
    pub fn fetch_limit(&self) -> i64 {
        i64::from(self.limit()) + 1
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page<T> {
    pub items: Vec<T>,
    pub next_cursor: Option<String>,
}

impl<T> Page<T> {
    /// Builds a page from rows fetched with `PageQuery::fetch_limit`.
    pub fn from_rows(mut rows: Vec<T>, query: &PageQuery, cursor: impl Fn(&T) -> String) -> Self {
        let limit = query.limit() as usize;
        let next_cursor = if rows.len() > limit {
            rows.truncate(limit);
            rows.last().map(cursor)
        } else {
            None
        };
        Self {
            items: rows,
            next_cursor,
        }
    }
}

/// Cursor for an ordering by a text key, then id: `<id>.<hex of key>`.
pub fn key_cursor(key: &str, id: Uuid) -> String {
    format!("{id}.{}", hex::encode(key))
}

/// Parses a `key_cursor`.
pub fn parse_key_cursor(cursor: &str) -> ApiResult<(String, Uuid)> {
    let invalid = || ApiError::invalid_request("Invalid cursor");
    let (id, key) = cursor.split_once('.').ok_or_else(invalid)?;
    let id = Uuid::parse_str(id).map_err(|_| invalid())?;
    let key = hex::decode(key)
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .ok_or_else(invalid)?;
    Ok((key, id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_cursor_round_trip_and_rejection() {
        let id = Uuid::now_v7();
        let cursor = key_cursor("heresy gaming. ünïcode", id);
        assert_eq!(
            parse_key_cursor(&cursor).unwrap(),
            ("heresy gaming. ünïcode".to_owned(), id)
        );
        for bad in [
            "",
            "nodot",
            "not-a-uuid.00",
            &format!("{id}.zz"),
            &format!("{id}.ff"),
        ] {
            assert!(parse_key_cursor(bad).is_err(), "{bad} is refused");
        }
    }

    fn query(limit: Option<u32>) -> PageQuery {
        PageQuery {
            cursor: None,
            limit,
        }
    }

    #[test]
    fn limit_is_clamped() {
        assert_eq!(query(None).limit(), DEFAULT_LIMIT);
        assert_eq!(query(Some(0)).limit(), 1);
        assert_eq!(query(Some(10_000)).limit(), MAX_LIMIT);
        assert_eq!(query(Some(2)).fetch_limit(), 3);
    }

    #[test]
    fn next_cursor_only_when_more_rows_exist() {
        let page = Page::from_rows(vec![1, 2, 3], &query(Some(2)), i32::to_string);
        assert_eq!(page.items, [1, 2]);
        assert_eq!(page.next_cursor.as_deref(), Some("2"));

        let page = Page::from_rows(vec![1, 2], &query(Some(2)), i32::to_string);
        assert_eq!(page.items, [1, 2]);
        assert_eq!(page.next_cursor, None);
    }
}

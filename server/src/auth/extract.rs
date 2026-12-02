//! Authentication extractors. Taking `Authenticated` or `InstanceAdmin` as a
//! handler argument is what makes a route private, so a handler cannot forget
//! the check and reviewers can see access rules in function signatures.

use axum::{
    extract::FromRequestParts,
    http::{HeaderMap, header, request::Parts},
};
use uuid::Uuid;

use super::{is_well_formed_token, resolve_session};
use crate::{AppState, api::ApiError};

/// The raw opaque session token from `Authorization: Bearer <token>`.
/// Only well-formed tokens (64 hex characters) are accepted.
pub struct BearerToken(pub String);

impl BearerToken {
    pub fn parse(headers: &HeaderMap) -> Option<Self> {
        let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
        let (scheme, token) = value.split_once(' ')?;
        (scheme.eq_ignore_ascii_case("Bearer") && is_well_formed_token(token))
            .then(|| Self(token.to_owned()))
    }
}

impl<S: Send + Sync> FromRequestParts<S> for BearerToken {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        Self::parse(&parts.headers).ok_or_else(ApiError::unauthorized)
    }
}

/// An active account holding a valid, unexpired, unrevoked session.
/// Suspended and disabled accounts never resolve.
#[derive(Clone, Copy, Debug)]
pub struct Authenticated {
    pub user_id: Uuid,
    pub session_id: Uuid,
    pub is_instance_admin: bool,
}

impl FromRequestParts<AppState> for Authenticated {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let BearerToken(token) = BearerToken::from_request_parts(parts, state).await?;
        let principal = resolve_session(&state.db, &token)
            .await
            .map_err(ApiError::internal)?
            .ok_or_else(ApiError::unauthorized)?;
        Ok(Self {
            user_id: principal.user_id,
            session_id: principal.session_id,
            is_instance_admin: principal.is_instance_admin,
        })
    }
}

/// An authenticated instance administrator. Other accounts receive 403.
#[derive(Clone, Copy, Debug)]
pub struct InstanceAdmin(pub Uuid);

impl FromRequestParts<AppState> for InstanceAdmin {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let session = Authenticated::from_request_parts(parts, state).await?;
        if !session.is_instance_admin {
            return Err(ApiError::forbidden());
        }
        Ok(Self(session.user_id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn headers(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(header::AUTHORIZATION, HeaderValue::from_str(value).unwrap());
        headers
    }

    #[test]
    fn bearer_parsing() {
        let token = "ab".repeat(32);
        assert_eq!(
            BearerToken::parse(&headers(&format!("Bearer {token}")))
                .unwrap()
                .0,
            token
        );
        assert!(BearerToken::parse(&headers(&format!("bearer {token}"))).is_some());
        assert!(BearerToken::parse(&headers(&format!("Basic {token}"))).is_none());
        assert!(BearerToken::parse(&headers("Bearer short")).is_none());
        assert!(BearerToken::parse(&headers(&format!("Bearer {}", "zz".repeat(32)))).is_none());
        assert!(BearerToken::parse(&HeaderMap::new()).is_none());
    }
}

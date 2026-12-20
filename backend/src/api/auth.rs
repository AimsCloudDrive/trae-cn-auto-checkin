use crate::audit::{self, AuditEvent, RequestMeta};
use crate::auth::{ensure_local_user, AuthUser};
use crate::error::ApiError;
use crate::models::{
    AuthResponse, SsoCallbackInput, SsoConfigResponse, SsoRefreshInput, SsoUser, User,
};
use crate::state::AppState;
use axum::extract::{Extension, State};
use axum::http::HeaderMap;
use axum::Json;
use mongodb::bson::doc;
use mongodb::Collection;
use serde::Deserialize;
use serde_json::json;

#[derive(Debug, Deserialize)]
struct SsoTokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: String,
    #[serde(default)]
    expires_in: i64,
    user: SsoUser,
}

/// 前端需要的接入参数，全部为公开信息。
pub async fn sso_config(State(state): State<AppState>) -> Json<SsoConfigResponse> {
    Json(SsoConfigResponse {
        issuer: state.cfg.sso_issuer.clone(),
        client_id: state.cfg.sso_client_id.clone(),
        redirect_uri: state.cfg.sso_redirect_uri.clone(),
    })
}

async fn exchange_token(
    state: &AppState,
    body: serde_json::Value,
) -> Result<AuthResponse, ApiError> {
    let url = format!("{}/oauth/token", state.cfg.sso_issuer);
    let response = state
        .http
        .post(&url)
        .json(&body)
        .send()
        .await
        .map_err(|error| ApiError::Internal(error.into()))?;
    let status = response.status();
    let payload: serde_json::Value = response.json().await.unwrap_or_else(|_| json!({}));

    if !status.is_success() {
        let code = payload
            .get("code")
            .and_then(|value| value.as_str())
            .unwrap_or_default();
        if status.as_u16() == 403 || code == "access_denied" {
            return Err(ApiError::AccessDenied);
        }
        if status.as_u16() == 401 {
            return Err(ApiError::Unauthorized);
        }
        let message = payload
            .get("error")
            .and_then(|value| value.as_str())
            .unwrap_or("统一登录校验失败");
        return Err(ApiError::BadRequest(message.to_string()));
    }

    let token_response: SsoTokenResponse = serde_json::from_value(payload)
        .map_err(|error| ApiError::BadRequest(format!("统一登录返回格式异常: {error}")))?;

    if token_response.access_token.is_empty() || token_response.user.sub.is_empty() {
        return Err(ApiError::BadRequest("统一登录返回内容不完整".to_string()));
    }
    if token_response.refresh_token.is_empty() {
        return Err(ApiError::BadRequest(
            "统一登录未返回 refresh_token".to_string(),
        ));
    }

    let user = ensure_local_user(state, &token_response.user).await?;
    Ok(AuthResponse {
        access_token: token_response.access_token,
        refresh_token: token_response.refresh_token,
        expires_in: if token_response.expires_in > 0 {
            token_response.expires_in
        } else {
            900
        },
        email: user.email,
        name: user.name.unwrap_or_default(),
        sub: token_response.user.sub,
    })
}

/// 用授权码向统一登录门户换取令牌；不再签发本站 JWT，也不建立应用会话。
pub async fn sso_callback(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<SsoCallbackInput>,
) -> Result<Json<AuthResponse>, ApiError> {
    if input.code.trim().is_empty() || input.code_verifier.trim().is_empty() {
        return Err(ApiError::BadRequest("登录回调参数不完整".to_string()));
    }

    let body = json!({
        "grant_type": "authorization_code",
        "code": input.code,
        "code_verifier": input.code_verifier,
        "redirect_uri": state.cfg.sso_redirect_uri,
        "client_id": state.cfg.sso_client_id,
        "client_secret": state.cfg.sso_client_secret,
    });
    let response = exchange_token(&state, body).await?;

    let meta = RequestMeta::from_headers(&headers);
    let event = AuditEvent::new("app.login", "success")
        .actor("user", Some(response.sub.clone()))
        .detail(json!({ "method": "oauth_pkce" }))
        .meta(&meta);
    audit::enqueue_best_effort(&state, event).await;

    Ok(Json(response))
}

/// 使用 refresh_token 向门户换取新令牌（客户端密钥只保存在签到后端）。
pub async fn sso_refresh(
    State(state): State<AppState>,
    Json(input): Json<SsoRefreshInput>,
) -> Result<Json<AuthResponse>, ApiError> {
    if input.refresh_token.trim().is_empty() {
        return Err(ApiError::BadRequest("缺少 refresh_token".to_string()));
    }
    let body = json!({
        "grant_type": "refresh_token",
        "refresh_token": input.refresh_token,
        "client_id": state.cfg.sso_client_id,
        "client_secret": state.cfg.sso_client_secret,
    });
    let response = exchange_token(&state, body).await?;
    Ok(Json(response))
}

#[derive(serde::Serialize)]
pub struct MeResponse {
    pub sub: String,
    pub email: String,
    pub name: Option<String>,
}

pub async fn me(
    State(state): State<AppState>,
    Extension(user): Extension<AuthUser>,
) -> Result<Json<MeResponse>, ApiError> {
    let users: Collection<User> = state.db.collection("users");
    let found = users
        .find_one(doc! { "_id": &user.id })
        .await?
        .ok_or(ApiError::Unauthorized)?;
    Ok(Json(MeResponse {
        sub: user.sso_sub,
        email: found.email,
        name: found.name,
    }))
}

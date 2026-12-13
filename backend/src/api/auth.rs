use crate::auth as security;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::models::{now_ms, AuthResponse, SsoCallbackInput, SsoConfigResponse, User};
use crate::state::AppState;
use axum::extract::{Extension, State};
use axum::Json;
use mongodb::bson::doc;
use mongodb::Collection;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

#[derive(Debug, Deserialize)]
struct SsoUser {
    sub: String,
    email: String,
    #[serde(default)]
    name: String,
}

#[derive(Debug, Deserialize)]
struct SsoTokenResponse {
    access_token: String,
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

/// 用授权码向统一登录门户换取 access token，再签发本站会话 JWT。
pub async fn sso_callback(
    State(state): State<AppState>,
    Json(input): Json<SsoCallbackInput>,
) -> Result<Json<AuthResponse>, ApiError> {
    if input.code.trim().is_empty() || input.code_verifier.trim().is_empty() {
        return Err(ApiError::BadRequest("登录回调参数不完整".to_string()));
    }

    let url = format!("{}/oauth/token", state.cfg.sso_issuer);
    let body = json!({
        "grant_type": "authorization_code",
        "code": input.code,
        "code_verifier": input.code_verifier,
        "redirect_uri": state.cfg.sso_redirect_uri,
        "client_id": state.cfg.sso_client_id,
        "client_secret": state.cfg.sso_client_secret,
    });

    let response = state.http.post(&url).json(&body).send().await?;
    let status = response.status();
    let payload: serde_json::Value = response.json().await.unwrap_or_else(|_| json!({}));

    if !status.is_success() {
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

    let sso_user = token_response.user;
    let users: Collection<User> = state.db.collection("users");
    let existing = match users.find_one(doc! { "sso_sub": &sso_user.sub }).await? {
        Some(user) => Some(user),
        // 兼容改造前的本地账号：首次统一登录时按邮箱认领
        None => {
            users
                .find_one(doc! {
                    "email": &sso_user.email,
                    "sso_sub": { "$exists": false },
                })
                .await?
        }
    };

    let user = match existing {
        Some(mut user) => {
            let needs_update = user.sso_sub != sso_user.sub
                || user.email != sso_user.email
                || user.name.as_deref() != Some(sso_user.name.as_str());
            if needs_update {
                users
                    .update_one(
                        doc! { "_id": &user.id },
                        doc! {
                            "$set": {
                                "sso_sub": &sso_user.sub,
                                "email": &sso_user.email,
                                "name": &sso_user.name,
                            },
                            "$unset": { "password_hash": "" },
                        },
                    )
                    .await?;
                user.sso_sub = sso_user.sub.clone();
                user.email = sso_user.email.clone();
                user.name = Some(sso_user.name.clone());
            }
            user
        }
        None => {
            let created = User {
                id: Uuid::new_v4().to_string(),
                sso_sub: sso_user.sub.clone(),
                email: sso_user.email.clone(),
                name: Some(sso_user.name.clone()),
                created_at: now_ms(),
            };
            match users.insert_one(&created).await {
                Ok(_) => created,
                // 并发首登时可能已被另一请求写入
                Err(error) => match users
                    .find_one(doc! { "sso_sub": &sso_user.sub })
                    .await?
                {
                    Some(user) => user,
                    None => return Err(error.into()),
                },
            }
        }
    };

    let token = security::issue_token(&state.cfg.jwt_secret, &user.id, state.cfg.jwt_ttl_hours)?;
    Ok(Json(AuthResponse {
        token,
        email: user.email,
    }))
}

#[derive(serde::Serialize)]
pub struct MeResponse {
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
        email: found.email,
        name: found.name,
    }))
}

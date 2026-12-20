use crate::error::ApiError;
use crate::models::{now_ms, SsoUser, User};
use crate::state::AppState;
use axum::extract::{Request, State};
use axum::http::header::AUTHORIZATION;
use axum::middleware::Next;
use axum::response::Response;
use mongodb::bson::doc;
use mongodb::Collection;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct AuthUser {
    /// 签到本地用户 _id，用于业务数据归属。
    pub id: String,
    /// 门户用户 sub，用于审计事件归属。
    pub sso_sub: String,
}

/// 调用门户 /oauth/userinfo 实时校验 access token、会话、用户状态与签到应用授权。
pub async fn fetch_userinfo(state: &AppState, token: &str) -> Result<SsoUser, ApiError> {
    let url = format!("{}/oauth/userinfo", state.cfg.sso_issuer);
    let response = state
        .http
        .get(&url)
        .bearer_auth(token)
        .send()
        .await
        .map_err(|error| ApiError::Internal(error.into()))?;
    let status = response.status();
    if status.is_success() {
        return response
            .json::<SsoUser>()
            .await
            .map_err(|error| ApiError::Internal(error.into()));
    }
    if status.as_u16() == 401 {
        return Err(ApiError::Unauthorized);
    }
    if status.as_u16() == 403 {
        return Err(ApiError::AccessDenied);
    }
    Err(ApiError::Internal(anyhow::anyhow!(
        "统一登录用户信息校验失败: HTTP {status}"
    )))
}

/// 根据门户用户 sub 查找或创建本地用户记录（仅作为业务数据归属映射，不承载会话）。
pub async fn ensure_local_user(state: &AppState, sso_user: &SsoUser) -> Result<User, ApiError> {
    let users: Collection<User> = state.db.collection("users");
    let existing = match users.find_one(doc! { "sso_sub": &sso_user.sub }).await? {
        Some(user) => Some(user),
        None => {
            if sso_user.email.is_empty() {
                None
            } else {
                users
                    .find_one(doc! {
                        "email": &sso_user.email,
                        "sso_sub": { "$exists": false },
                    })
                    .await?
            }
        }
    };

    let name = if sso_user.name.trim().is_empty() {
        None
    } else {
        Some(sso_user.name.clone())
    };

    match existing {
        Some(mut user) => {
            if user.sso_sub != sso_user.sub || user.email != sso_user.email || user.name != name {
                users
                    .update_one(
                        doc! { "_id": &user.id },
                        doc! {
                            "$set": {
                                "sso_sub": &sso_user.sub,
                                "email": &sso_user.email,
                                "name": name.clone(),
                            },
                            "$unset": { "password_hash": "" },
                        },
                    )
                    .await?;
                user.sso_sub = sso_user.sub.clone();
                user.email = sso_user.email.clone();
                user.name = name;
            }
            Ok(user)
        }
        None => {
            let created = User {
                id: Uuid::new_v4().to_string(),
                sso_sub: sso_user.sub.clone(),
                email: sso_user.email.clone(),
                name,
                created_at: now_ms(),
            };
            match users.insert_one(&created).await {
                Ok(_) => Ok(created),
                Err(error) => match users.find_one(doc! { "sso_sub": &sso_user.sub }).await? {
                    Some(user) => Ok(user),
                    None => Err(error.into()),
                },
            }
        }
    }
}

pub async fn require_auth(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let header = request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    let token = header
        .strip_prefix("Bearer ")
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or(ApiError::Unauthorized)?;

    let sso_user = fetch_userinfo(&state, token).await?;
    if sso_user.sub.is_empty() {
        return Err(ApiError::Unauthorized);
    }
    let local = ensure_local_user(&state, &sso_user).await?;
    request.extensions_mut().insert(AuthUser {
        id: local.id,
        sso_sub: sso_user.sub,
    });
    Ok(next.run(request).await)
}

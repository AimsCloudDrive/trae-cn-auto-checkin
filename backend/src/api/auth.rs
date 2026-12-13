use crate::auth as security;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::models::{now_ms, AuthResponse, LoginInput, RegisterInput, User};
use crate::state::AppState;
use axum::extract::{Extension, State};
use axum::Json;
use mongodb::bson::doc;
use mongodb::Collection;
use uuid::Uuid;

fn valid_email(email: &str) -> bool {
    let email = email.trim();
    email.len() >= 5 && email.contains('@') && !email.starts_with('@') && !email.ends_with('@')
}

pub async fn register(
    State(state): State<AppState>,
    Json(input): Json<RegisterInput>,
) -> Result<Json<AuthResponse>, ApiError> {
    let email = input.email.trim().to_lowercase();
    if !valid_email(&email) {
        return Err(ApiError::BadRequest("邮箱格式不正确".to_string()));
    }
    if input.password.chars().count() < 8 {
        return Err(ApiError::BadRequest("密码至少 8 位".to_string()));
    }

    let users: Collection<User> = state.db.collection("users");
    if users.find_one(doc! { "email": &email }).await?.is_some() {
        return Err(ApiError::Conflict("该邮箱已注册".to_string()));
    }

    let user = User {
        id: Uuid::new_v4().to_string(),
        email: email.clone(),
        password_hash: security::hash_password(&input.password)
            .map_err(|error| ApiError::Internal(anyhow::anyhow!(error)))?,
        created_at: now_ms(),
    };
    users.insert_one(&user).await?;

    let token = security::issue_token(&state.cfg.jwt_secret, &user.id, state.cfg.jwt_ttl_hours)?;
    Ok(Json(AuthResponse { token, email }))
}

pub async fn login(
    State(state): State<AppState>,
    Json(input): Json<LoginInput>,
) -> Result<Json<AuthResponse>, ApiError> {
    let email = input.email.trim().to_lowercase();
    let users: Collection<User> = state.db.collection("users");
    let user = users
        .find_one(doc! { "email": &email })
        .await?
        .ok_or(ApiError::Unauthorized)?;

    if !security::verify_password(&input.password, &user.password_hash) {
        return Err(ApiError::Unauthorized);
    }

    let token = security::issue_token(&state.cfg.jwt_secret, &user.id, state.cfg.jwt_ttl_hours)?;
    Ok(Json(AuthResponse { token, email }))
}

#[derive(serde::Serialize)]
pub struct MeResponse {
    pub email: String,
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
    Ok(Json(MeResponse { email: found.email }))
}

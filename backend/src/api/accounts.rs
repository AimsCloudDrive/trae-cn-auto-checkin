use crate::audit::{self, AuditEvent, RequestMeta};
use crate::auth::AuthUser;
use crate::crypto;
use crate::error::ApiError;
use crate::models::{now_ms, AccountInput, AccountView, Task, TraeAccount};
use crate::state::AppState;
use axum::extract::{Extension, Path, State};
use axum::http::HeaderMap;
use axum::Json;
use futures::TryStreamExt;
use mongodb::bson::doc;
use mongodb::Collection;
use serde_json::json;
use uuid::Uuid;

/// 浏览器复制出来的 Cookie 常带 "Cookie:" 前缀和换行，这里统一整理成一行。
fn sanitize_cookie(raw: &str) -> String {
    let body = raw
        .strip_prefix("Cookie:")
        .or_else(|| raw.strip_prefix("cookie:"))
        .unwrap_or(raw);
    body.split(['\r', '\n'])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("; ")
}

pub async fn list(
    State(state): State<AppState>,
    Extension(user): Extension<AuthUser>,
) -> Result<Json<Vec<AccountView>>, ApiError> {
    let accounts: Collection<TraeAccount> = state.db.collection("accounts");
    let mut cursor = accounts
        .find(doc! { "user_id": &user.id })
        .sort(doc! { "created_at": -1 })
        .await?;

    let mut result = Vec::new();
    while let Some(account) = cursor.try_next().await? {
        result.push(AccountView::from(account));
    }
    Ok(Json(result))
}

pub async fn create(
    State(state): State<AppState>,
    Extension(user): Extension<AuthUser>,
    headers: HeaderMap,
    Json(input): Json<AccountInput>,
) -> Result<Json<AccountView>, ApiError> {
    let label = input.label.trim();
    let device_id = input.device_id.trim();
    let auth_type = if input.auth_type.trim() == "cookie" {
        "cookie"
    } else {
        "jwt"
    };
    let secret = if auth_type == "cookie" {
        sanitize_cookie(input.token.trim())
    } else {
        input.token.trim().to_string()
    };

    if label.is_empty() {
        return Err(ApiError::BadRequest("账号名称不能为空".to_string()));
    }
    if secret.is_empty() {
        return Err(ApiError::BadRequest("token 或 Cookie 不能为空".to_string()));
    }

    let now = now_ms();
    let account = TraeAccount {
        id: Uuid::new_v4().to_string(),
        user_id: user.id.clone(),
        label: label.to_string(),
        token_enc: crypto::encrypt(&state.cfg.credential_key, &secret)?,
        device_id_enc: crypto::encrypt(&state.cfg.credential_key, device_id)?,
        auth_type: auth_type.to_string(),
        trae_user_id: input
            .trae_user_id
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty()),
        region: input
            .region
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty()),
        status: "active".to_string(),
        last_error: None,
        created_at: now,
        updated_at: now,
    };

    let accounts: Collection<TraeAccount> = state.db.collection("accounts");
    accounts.insert_one(&account).await?;

    let meta = RequestMeta::from_headers(&headers);
    let event = AuditEvent::new("account.create", "success")
        .actor("user", Some(user.sso_sub.clone()))
        .target("account", account.id.clone())
        .detail(json!({
            "account_id": account.id,
            "label": account.label,
            "auth_type": account.auth_type,
            "region": account.region,
        }))
        .meta(&meta);
    audit::enqueue_best_effort(&state, event).await;

    Ok(Json(AccountView::from(account)))
}

pub async fn delete(
    State(state): State<AppState>,
    Extension(user): Extension<AuthUser>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let accounts: Collection<TraeAccount> = state.db.collection("accounts");
    let task_collection: Collection<Task> = state.db.collection("tasks");

    let account = accounts
        .find_one(doc! { "_id": &id, "user_id": &user.id })
        .await?;
    let Some(account) = account else {
        return Err(ApiError::NotFound);
    };
    let deleted_tasks = task_collection
        .count_documents(doc! { "account_id": &id, "user_id": &user.id })
        .await? as i64;

    let deleted = accounts
        .delete_one(doc! { "_id": &id, "user_id": &user.id })
        .await?;
    if deleted.deleted_count == 0 {
        return Err(ApiError::NotFound);
    }

    task_collection
        .delete_many(doc! { "account_id": &id, "user_id": &user.id })
        .await?;

    let meta = RequestMeta::from_headers(&headers);
    let event = AuditEvent::new("account.delete", "success")
        .actor("user", Some(user.sso_sub.clone()))
        .target("account", id.clone())
        .detail(json!({
            "account_id": id,
            "label": account.label,
            "deleted_tasks": deleted_tasks,
        }))
        .meta(&meta);
    audit::enqueue_best_effort(&state, event).await;

    Ok(Json(json!({ "ok": true })))
}

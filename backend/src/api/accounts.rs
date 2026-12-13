use crate::auth::AuthUser;
use crate::crypto;
use crate::error::ApiError;
use crate::models::{now_ms, AccountInput, AccountView, Task, TraeAccount};
use crate::state::AppState;
use axum::extract::{Extension, Path, State};
use axum::Json;
use futures::TryStreamExt;
use mongodb::bson::doc;
use mongodb::Collection;
use uuid::Uuid;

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
    Json(input): Json<AccountInput>,
) -> Result<Json<AccountView>, ApiError> {
    let label = input.label.trim();
    let token = input.token.trim();
    let device_id = input.device_id.trim();

    if label.is_empty() {
        return Err(ApiError::BadRequest("账号名称不能为空".to_string()));
    }
    if token.is_empty() || device_id.is_empty() {
        return Err(ApiError::BadRequest(
            "token 和 device_id 均为必填".to_string(),
        ));
    }

    let now = now_ms();
    let account = TraeAccount {
        id: Uuid::new_v4().to_string(),
        user_id: user.id.clone(),
        label: label.to_string(),
        token_enc: crypto::encrypt(&state.cfg.credential_key, token)?,
        device_id_enc: crypto::encrypt(&state.cfg.credential_key, device_id)?,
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
    Ok(Json(AccountView::from(account)))
}

pub async fn delete(
    State(state): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let accounts: Collection<TraeAccount> = state.db.collection("accounts");
    let task_collection: Collection<Task> = state.db.collection("tasks");

    let deleted = accounts
        .delete_one(doc! { "_id": &id, "user_id": &user.id })
        .await?;
    if deleted.deleted_count == 0 {
        return Err(ApiError::NotFound);
    }

    task_collection
        .delete_many(doc! { "account_id": &id, "user_id": &user.id })
        .await?;

    Ok(Json(serde_json::json!({ "ok": true })))
}

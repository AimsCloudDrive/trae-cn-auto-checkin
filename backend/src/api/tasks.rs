use crate::audit::{self, AuditEvent, RequestMeta};
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::models::{now_ms, Task, TaskInput, TaskView, ToggleInput, TraeAccount};
use crate::scheduler;
use crate::state::AppState;
use axum::extract::{Extension, Path, State};
use axum::http::HeaderMap;
use axum::Json;
use futures::TryStreamExt;
use mongodb::bson::{doc, Bson};
use mongodb::Collection;
use serde_json::json;
use uuid::Uuid;

struct TaskFields {
    account_id: String,
    name: String,
    hour: i32,
    minute: i32,
    cron: String,
    timezone: String,
    notify_emails: Vec<String>,
}

async fn validate(
    state: &AppState,
    user_id: &str,
    input: TaskInput,
) -> Result<TaskFields, ApiError> {
    let name = input.name.trim().to_string();
    if name.is_empty() {
        return Err(ApiError::BadRequest("任务名称不能为空".to_string()));
    }

    let accounts: Collection<TraeAccount> = state.db.collection("accounts");
    if accounts
        .find_one(doc! { "_id": &input.account_id, "user_id": user_id })
        .await?
        .is_none()
    {
        return Err(ApiError::BadRequest("账号不存在".to_string()));
    }

    let cron = scheduler::build_cron(input.hour, input.minute).map_err(ApiError::BadRequest)?;
    let timezone = input.timezone.trim().to_string();
    if !scheduler::validate_timezone(&timezone) {
        return Err(ApiError::BadRequest(format!("无效的时区：{timezone}")));
    }

    let mut emails = Vec::new();
    for raw in input.notify_emails {
        let email = raw.trim().to_string();
        if email.is_empty() {
            continue;
        }
        if !email.contains('@') {
            return Err(ApiError::BadRequest(format!("邮箱格式不正确：{email}")));
        }
        emails.push(email);
    }

    Ok(TaskFields {
        account_id: input.account_id,
        name,
        hour: input.hour,
        minute: input.minute,
        cron,
        timezone,
        notify_emails: emails,
    })
}

async fn enqueue_task_event(
    state: &AppState,
    headers: &HeaderMap,
    user: &AuthUser,
    action: &str,
    task: &Task,
    extra: serde_json::Value,
) {
    let meta = RequestMeta::from_headers(headers);
    let mut detail = json!({
        "task_id": task.id,
        "name": task.name,
        "hour": task.hour,
        "minute": task.minute,
        "timezone": task.timezone,
        "enabled": task.enabled,
    });
    if let (Some(target), Some(extra)) = (detail.as_object_mut(), extra.as_object()) {
        for (key, value) in extra {
            target.insert(key.clone(), value.clone());
        }
    }
    let event = AuditEvent::new(action, "success")
        .actor("user", Some(user.sso_sub.clone()))
        .target("task", task.id.clone())
        .detail(detail)
        .meta(&meta);
    audit::enqueue_best_effort(state, event).await;
}

pub async fn list(
    State(state): State<AppState>,
    Extension(user): Extension<AuthUser>,
) -> Result<Json<Vec<TaskView>>, ApiError> {
    let tasks: Collection<Task> = state.db.collection("tasks");
    let mut cursor = tasks
        .find(doc! { "user_id": &user.id })
        .sort(doc! { "created_at": -1 })
        .await?;

    let mut result = Vec::new();
    while let Some(task) = cursor.try_next().await? {
        result.push(TaskView::from(task));
    }
    Ok(Json(result))
}

pub async fn create(
    State(state): State<AppState>,
    Extension(user): Extension<AuthUser>,
    headers: HeaderMap,
    Json(input): Json<TaskInput>,
) -> Result<Json<TaskView>, ApiError> {
    let enabled = input.enabled.unwrap_or(true);
    let fields = validate(&state, &user.id, input).await?;
    let now = now_ms();
    let next_run_at = scheduler::next_run_at(&fields.cron, &fields.timezone, now)
        .map_err(ApiError::BadRequest)?;

    let task = Task {
        id: Uuid::new_v4().to_string(),
        user_id: user.id.clone(),
        account_id: fields.account_id,
        name: fields.name,
        hour: fields.hour,
        minute: fields.minute,
        cron: fields.cron,
        timezone: fields.timezone,
        notify_emails: fields.notify_emails,
        enabled,
        force_run: false,
        next_run_at,
        locked_until: None,
        last_run_at: None,
        created_at: now,
        updated_at: now,
    };

    let tasks: Collection<Task> = state.db.collection("tasks");
    tasks.insert_one(&task).await?;
    enqueue_task_event(
        &state,
        &headers,
        &user,
        "task.create",
        &task,
        json!({ "account_id": task.account_id }),
    )
    .await;
    Ok(Json(TaskView::from(task)))
}

pub async fn update(
    State(state): State<AppState>,
    Extension(user): Extension<AuthUser>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(input): Json<TaskInput>,
) -> Result<Json<TaskView>, ApiError> {
    let tasks: Collection<Task> = state.db.collection("tasks");
    let existing = tasks
        .find_one(doc! { "_id": &id, "user_id": &user.id })
        .await?
        .ok_or(ApiError::NotFound)?;

    let enabled = input.enabled.unwrap_or(existing.enabled);
    let fields = validate(&state, &user.id, input).await?;
    let next_run_at = scheduler::next_run_at(&fields.cron, &fields.timezone, now_ms())
        .map_err(ApiError::BadRequest)?;

    tasks
        .update_one(
            doc! { "_id": &id, "user_id": &user.id },
            doc! { "$set": {
                "account_id": &fields.account_id,
                "name": &fields.name,
                "hour": fields.hour,
                "minute": fields.minute,
                "cron": &fields.cron,
                "timezone": &fields.timezone,
                "notify_emails": &fields.notify_emails,
                "enabled": enabled,
                "force_run": false,
                "next_run_at": next_run_at,
                "locked_until": Bson::Null,
                "updated_at": now_ms()
            }},
        )
        .await?;

    let task = tasks
        .find_one(doc! { "_id": &id, "user_id": &user.id })
        .await?
        .ok_or(ApiError::NotFound)?;
    enqueue_task_event(
        &state,
        &headers,
        &user,
        "task.update",
        &task,
        json!({ "account_id": task.account_id }),
    )
    .await;
    Ok(Json(TaskView::from(task)))
}

pub async fn toggle(
    State(state): State<AppState>,
    Extension(user): Extension<AuthUser>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(input): Json<ToggleInput>,
) -> Result<Json<TaskView>, ApiError> {
    let tasks: Collection<Task> = state.db.collection("tasks");
    let task = tasks
        .find_one(doc! { "_id": &id, "user_id": &user.id })
        .await?
        .ok_or(ApiError::NotFound)?;

    let next_run_at = if input.enabled {
        scheduler::next_run_at(&task.cron, &task.timezone, now_ms())
            .map_err(ApiError::BadRequest)?
    } else {
        task.next_run_at
    };

    tasks
        .update_one(
            doc! { "_id": &id, "user_id": &user.id },
            doc! { "$set": {
                "enabled": input.enabled,
                "force_run": false,
                "next_run_at": next_run_at,
                "locked_until": Bson::Null,
                "updated_at": now_ms()
            }},
        )
        .await?;

    let task = tasks
        .find_one(doc! { "_id": &id, "user_id": &user.id })
        .await?
        .ok_or(ApiError::NotFound)?;
    enqueue_task_event(
        &state,
        &headers,
        &user,
        "task.toggle",
        &task,
        json!({ "enabled": task.enabled }),
    )
    .await;
    Ok(Json(TaskView::from(task)))
}

pub async fn run_now(
    State(state): State<AppState>,
    Extension(user): Extension<AuthUser>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let tasks: Collection<Task> = state.db.collection("tasks");
    let result = tasks
        .update_one(
            doc! { "_id": &id, "user_id": &user.id },
            doc! { "$set": {
                "force_run": true,
                "locked_until": Bson::Null,
                "updated_at": now_ms()
            }},
        )
        .await?;
    if result.matched_count == 0 {
        return Err(ApiError::NotFound);
    }
    if let Some(task) = tasks.find_one(doc! { "_id": &id, "user_id": &user.id }).await? {
        enqueue_task_event(
            &state,
            &headers,
            &user,
            "task.run_now",
            &task,
            json!({ "trigger": "manual" }),
        )
        .await;
    }
    Ok(Json(json!({ "ok": true })))
}

pub async fn delete(
    State(state): State<AppState>,
    Extension(user): Extension<AuthUser>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let tasks: Collection<Task> = state.db.collection("tasks");
    let task = tasks
        .find_one(doc! { "_id": &id, "user_id": &user.id })
        .await?;
    let result = tasks
        .delete_one(doc! { "_id": &id, "user_id": &user.id })
        .await?;
    if result.deleted_count == 0 {
        return Err(ApiError::NotFound);
    }
    if let Some(task) = task {
        let meta = RequestMeta::from_headers(&headers);
        let event = AuditEvent::new("task.delete", "success")
            .actor("user", Some(user.sso_sub.clone()))
            .target("task", task.id.clone())
            .detail(json!({
                "task_id": task.id,
                "name": task.name,
                "account_id": task.account_id,
            }))
            .meta(&meta);
        audit::enqueue_best_effort(&state, event).await;
    }
    Ok(Json(json!({ "ok": true })))
}

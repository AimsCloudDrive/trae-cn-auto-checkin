use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::models::{RunView, TaskRun};
use crate::state::AppState;
use axum::extract::{Extension, Query, State};
use axum::Json;
use futures::TryStreamExt;
use mongodb::bson::doc;
use mongodb::Collection;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct RunQuery {
    pub task_id: Option<String>,
    pub limit: Option<i64>,
}

pub async fn list(
    State(state): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Query(query): Query<RunQuery>,
) -> Result<Json<Vec<RunView>>, ApiError> {
    let limit = query.limit.unwrap_or(50).clamp(1, 200);
    let mut filter = doc! { "user_id": &user.id };
    if let Some(task_id) = query.task_id.filter(|value| !value.is_empty()) {
        filter.insert("task_id", task_id);
    }

    let runs: Collection<TaskRun> = state.db.collection("task_runs");
    let mut cursor = runs
        .find(filter)
        .sort(doc! { "started_at": -1 })
        .limit(limit)
        .await?;

    let mut result = Vec::new();
    while let Some(run) = cursor.try_next().await? {
        result.push(RunView::from(run));
    }
    Ok(Json(result))
}

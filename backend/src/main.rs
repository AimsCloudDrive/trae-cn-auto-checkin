mod api;
mod audit;
mod auth;
mod config;
mod crypto;
mod error;
mod mailer;
mod models;
mod scheduler;
mod state;
mod trae;

use crate::auth::require_auth;
use crate::config::Config;
use crate::mailer::Mailer;
use crate::models::{AuditOutbox, Task, TaskRun, TraeAccount, User};
use crate::state::AppState;
use crate::trae::TraeClient;
use axum::extract::State;
use axum::http::HeaderValue;
use axum::routing::{delete, get, patch, post, put};
use axum::{middleware, Json, Router};
use mongodb::bson::doc;
use mongodb::options::IndexOptions;
use mongodb::{Database, IndexModel};
use std::sync::Arc;
use tower_http::cors::{Any, CorsLayer};
use tower_http::trace::TraceLayer;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    dotenvy::dotenv().ok();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "trae_checkin_server=info,tower_http=info".into()),
        )
        .init();

    let cfg = Config::from_env()?;
    let client = mongodb::Client::with_uri_str(&cfg.mongodb_uri).await?;
    let db = client.database(&cfg.mongodb_db);
    ensure_indexes(&db).await?;

    let mailer = Arc::new(Mailer::new(&cfg)?);
    let trae = Arc::new(TraeClient::new(&cfg.trae_api_base)?);
    let state = AppState {
        db,
        cfg: Arc::new(cfg),
        mailer,
        trae,
        http: reqwest::Client::new(),
    };

    tokio::spawn(scheduler::run(state.clone()));
    tokio::spawn(audit::run(state.clone()));

    let app = build_router(state.clone());
    let listener = tokio::net::TcpListener::bind(&state.cfg.bind_addr).await?;
    tracing::info!(addr = %state.cfg.bind_addr, "server listening");
    axum::serve(listener, app).await?;
    Ok(())
}

fn build_router(state: AppState) -> Router {
    let protected = Router::new()
        .route("/api/auth/me", get(api::auth::me))
        .route(
            "/api/accounts",
            get(api::accounts::list).post(api::accounts::create),
        )
        .route("/api/accounts/:id", delete(api::accounts::delete))
        .route("/api/tasks", get(api::tasks::list).post(api::tasks::create))
        .route(
            "/api/tasks/:id",
            put(api::tasks::update).delete(api::tasks::delete),
        )
        .route("/api/tasks/:id/toggle", patch(api::tasks::toggle))
        .route("/api/tasks/:id/run-now", post(api::tasks::run_now))
        .route("/api/runs", get(api::runs::list))
        .route_layer(middleware::from_fn_with_state(state.clone(), require_auth));

    let cors = match &state.cfg.cors_origin {
        Some(origin) => CorsLayer::new()
            .allow_origin(
                origin
                    .parse::<HeaderValue>()
                    .expect("CORS_ORIGIN 不是合法值"),
            )
            .allow_methods(Any)
            .allow_headers(Any),
        None => CorsLayer::new()
            .allow_origin(Any)
            .allow_methods(Any)
            .allow_headers(Any),
    };

    Router::new()
        .route("/api/health", get(health))
        .route("/api/auth/sso/config", get(api::auth::sso_config))
        .route("/api/auth/sso/callback", post(api::auth::sso_callback))
        .route("/api/auth/sso/refresh", post(api::auth::sso_refresh))
        .merge(protected)
        .layer(cors)
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

async fn health(State(state): State<AppState>) -> Json<serde_json::Value> {
    let pending = audit::pending_count(&state).await;
    Json(serde_json::json!({ "ok": true, "audit_outbox_pending": pending }))
}

async fn ensure_indexes(db: &Database) -> anyhow::Result<()> {
    db.collection::<User>("users")
        .create_index(
            IndexModel::builder()
                .keys(doc! { "sso_sub": 1 })
                .options(
                    IndexOptions::builder()
                        .unique(true)
                        .partial_filter_expression(doc! {
                            "sso_sub": { "$type": "string" }
                        })
                        .build(),
                )
                .build(),
        )
        .await?;

    db.collection::<TraeAccount>("accounts")
        .create_index(IndexModel::builder().keys(doc! { "user_id": 1 }).build())
        .await?;

    db.collection::<Task>("tasks")
        .create_index(
            IndexModel::builder()
                .keys(doc! { "enabled": 1, "next_run_at": 1 })
                .build(),
        )
        .await?;
    db.collection::<Task>("tasks")
        .create_index(IndexModel::builder().keys(doc! { "user_id": 1 }).build())
        .await?;

    db.collection::<TaskRun>("task_runs")
        .create_index(
            IndexModel::builder()
                .keys(doc! { "user_id": 1, "started_at": -1 })
                .build(),
        )
        .await?;
    db.collection::<TaskRun>("task_runs")
        .create_index(IndexModel::builder().keys(doc! { "task_id": 1 }).build())
        .await?;

    let outbox: mongodb::Collection<AuditOutbox> = db.collection("audit_outbox");
    outbox
        .create_index(
            IndexModel::builder()
                .keys(doc! { "status": 1, "next_retry_at": 1 })
                .build(),
        )
        .await?;
    outbox
        .create_index(IndexModel::builder().keys(doc! { "sent_at": 1 }).build())
        .await?;

    Ok(())
}

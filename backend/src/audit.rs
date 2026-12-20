use crate::models::{now_ms, AuditOutbox, User};
use crate::state::AppState;
use axum::http::HeaderMap;
use futures::TryStreamExt;
use mongodb::bson::{doc, Bson};
use mongodb::Collection;
use serde_json::{json, Value};
use std::time::Duration;
use tokio::time::interval;
use uuid::Uuid;

const FLUSH_INTERVAL_SECONDS: u64 = 2;
const BATCH_SIZE: i64 = 50;

#[derive(Debug, Clone)]
pub struct RequestMeta {
    pub request_id: String,
    pub ip: Option<String>,
    pub user_agent: Option<String>,
}

impl RequestMeta {
    pub fn from_headers(headers: &HeaderMap) -> Self {
        let request_id = headers
            .get("x-request-id")
            .and_then(|value| value.to_str().ok())
            .map(|value| value.chars().take(128).collect())
            .filter(|value: &String| !value.is_empty())
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let ip = headers
            .get("x-forwarded-for")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(',').next())
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        let user_agent = headers
            .get("user-agent")
            .and_then(|value| value.to_str().ok())
            .map(|value| value.chars().take(512).collect());
        Self {
            request_id,
            ip,
            user_agent,
        }
    }
}

#[derive(Debug, Clone)]
pub struct AuditEvent {
    pub event_id: String,
    pub occurred_at: i64,
    pub actor_type: String,
    pub actor_sub: Option<String>,
    pub action: String,
    pub target_type: Option<String>,
    pub target_id: Option<String>,
    pub outcome: String,
    pub detail: Option<Value>,
    pub request_id: Option<String>,
    pub ip: Option<String>,
    pub user_agent: Option<String>,
}

impl AuditEvent {
    pub fn new(action: &str, outcome: &str) -> Self {
        Self {
            event_id: Uuid::new_v4().to_string(),
            occurred_at: now_ms(),
            actor_type: "user".to_string(),
            actor_sub: None,
            action: action.to_string(),
            target_type: None,
            target_id: None,
            outcome: outcome.to_string(),
            detail: None,
            request_id: None,
            ip: None,
            user_agent: None,
        }
    }

    pub fn actor(mut self, actor_type: &str, actor_sub: Option<String>) -> Self {
        self.actor_type = actor_type.to_string();
        self.actor_sub = actor_sub;
        self
    }

    pub fn target(mut self, target_type: &str, target_id: impl Into<String>) -> Self {
        self.target_type = Some(target_type.to_string());
        self.target_id = Some(target_id.into());
        self
    }

    pub fn detail(mut self, detail: Value) -> Self {
        self.detail = Some(detail);
        self
    }

    pub fn meta(mut self, meta: &RequestMeta) -> Self {
        self.request_id = Some(meta.request_id.clone());
        self.ip = meta.ip.clone();
        self.user_agent = meta.user_agent.clone();
        self
    }

    fn to_payload(&self) -> Value {
        json!({
            "event_id": self.event_id,
            "occurred_at": self.occurred_at,
            "actor_type": self.actor_type,
            "actor_sub": self.actor_sub,
            "action": self.action,
            "target_type": self.target_type,
            "target_id": self.target_id,
            "outcome": self.outcome,
            "detail": self.detail,
            "request_id": self.request_id,
            "ip": self.ip,
            "user_agent": self.user_agent,
        })
    }
}

pub async fn enqueue(state: &AppState, event: AuditEvent) -> Result<(), mongodb::error::Error> {
    let outbox: Collection<AuditOutbox> = state.db.collection("audit_outbox");
    let record = AuditOutbox {
        id: event.event_id.clone(),
        payload: event.to_payload(),
        status: "pending".to_string(),
        attempts: 0,
        next_retry_at: 0,
        last_error: None,
        created_at: now_ms(),
        sent_at: None,
    };
    outbox.insert_one(&record).await?;
    Ok(())
}

pub async fn enqueue_best_effort(state: &AppState, event: AuditEvent) {
    if let Err(error) = enqueue(state, event).await {
        tracing::error!(error = %error, "写入本地审计 outbox 失败");
    }
}

pub async fn sso_sub_for_local_user(state: &AppState, local_user_id: &str) -> Option<String> {
    let users: Collection<User> = state.db.collection("users");
    users
        .find_one(doc! { "_id": local_user_id })
        .await
        .ok()
        .flatten()
        .map(|user| user.sso_sub)
        .filter(|value| !value.is_empty())
}

pub async fn run(state: AppState) {
    let mut ticker = interval(Duration::from_secs(FLUSH_INTERVAL_SECONDS));
    tracing::info!("审计 outbox 上报 worker 已启动");
    loop {
        ticker.tick().await;
        if let Err(error) = flush(&state).await {
            tracing::warn!(error = %error, "审计 outbox 上报失败");
        }
        cleanup(&state).await;
    }
}

async fn flush(state: &AppState) -> anyhow::Result<()> {
    let outbox: Collection<AuditOutbox> = state.db.collection("audit_outbox");
    let now = now_ms();
    let mut cursor = outbox
        .find(doc! {
            "status": "pending",
            "next_retry_at": { "$lte": now },
        })
        .sort(doc! { "created_at": 1 })
        .limit(BATCH_SIZE)
        .await?;

    let mut ids = Vec::new();
    let mut events = Vec::new();
    while let Some(record) = cursor.try_next().await? {
        ids.push(record.id);
        events.push(record.payload);
    }
    if ids.is_empty() {
        return Ok(());
    }

    let url = format!("{}/api/audit/events", state.cfg.sso_issuer);
    let body = json!({
        "client_id": state.cfg.sso_client_id,
        "client_secret": state.cfg.sso_client_secret,
        "events": events,
    });
    let response = state.http.post(&url).json(&body).send().await;
    match response {
        Ok(response) if response.status().is_success() => {
            outbox
                .update_many(
                    doc! { "_id": { "$in": &ids } },
                    doc! { "$set": { "status": "sent", "sent_at": now_ms(), "last_error": Bson::Null } },
                )
                .await?;
            tracing::debug!(count = ids.len(), "审计事件已上报");
        }
        Ok(response) => {
            let status = response.status();
            let text = response.text().await.unwrap_or_default();
            let message = format!("HTTP {status}: {}", text.chars().take(300).collect::<String>());
            mark_failed(state, &ids, &message).await?;
        }
        Err(error) => {
            mark_failed(state, &ids, &error.to_string()).await?;
        }
    }
    Ok(())
}

async fn mark_failed(state: &AppState, ids: &[String], message: &str) -> anyhow::Result<()> {
    let outbox: Collection<AuditOutbox> = state.db.collection("audit_outbox");
    let now = now_ms();
    for id in ids {
        let record = outbox.find_one(doc! { "_id": id }).await?;
        let attempts = record.map(|item| item.attempts).unwrap_or(0) + 1;
        let delay_seconds = (1i64 << attempts.min(8)).min(300);
        outbox
            .update_one(
                doc! { "_id": id },
                doc! { "$set": {
                    "attempts": attempts,
                    "next_retry_at": now + delay_seconds * 1000,
                    "last_error": message.chars().take(500).collect::<String>(),
                }},
            )
            .await?;
    }
    Ok(())
}

async fn cleanup(state: &AppState) {
    let outbox: Collection<AuditOutbox> = state.db.collection("audit_outbox");
    let cutoff = now_ms() - 7 * 86_400_000;
    let _ = outbox
        .delete_many(doc! {
            "status": "sent",
            "sent_at": { "$lt": cutoff },
        })
        .await;
}

pub async fn pending_count(state: &AppState) -> i64 {
    let outbox: Collection<AuditOutbox> = state.db.collection("audit_outbox");
    outbox
        .count_documents(doc! { "status": "pending" })
        .await
        .unwrap_or(0) as i64
}

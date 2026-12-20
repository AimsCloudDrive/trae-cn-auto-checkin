use serde::{Deserialize, Serialize};

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct User {
    #[serde(rename = "_id")]
    pub id: String,
    #[serde(default)]
    pub sso_sub: String,
    pub email: String,
    pub name: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraeAccount {
    #[serde(rename = "_id")]
    pub id: String,
    pub user_id: String,
    pub label: String,
    pub token_enc: String,
    pub device_id_enc: String,
    /// jwt（默认，Cloud-IDE-JWT）或 cookie（网页版登录态）。
    #[serde(default)]
    pub auth_type: String,
    pub trae_user_id: Option<String>,
    pub region: Option<String>,
    pub status: String,
    pub last_error: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Task {
    #[serde(rename = "_id")]
    pub id: String,
    pub user_id: String,
    pub account_id: String,
    pub name: String,
    pub hour: i32,
    pub minute: i32,
    pub cron: String,
    pub timezone: String,
    pub notify_emails: Vec<String>,
    pub enabled: bool,
    #[serde(default)]
    pub force_run: bool,
    pub next_run_at: i64,
    pub locked_until: Option<i64>,
    pub last_run_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskRun {
    #[serde(rename = "_id")]
    pub id: String,
    pub user_id: String,
    pub task_id: String,
    pub task_name: String,
    pub account_id: String,
    pub account_label: String,
    pub status: String,
    pub message: String,
    pub credits: Option<f64>,
    pub balance: Option<f64>,
    pub email_status: String,
    pub started_at: i64,
    pub finished_at: i64,
}

#[derive(Debug, Serialize)]
pub struct AccountView {
    pub id: String,
    pub label: String,
    pub auth_type: String,
    pub trae_user_id: Option<String>,
    pub region: Option<String>,
    pub status: String,
    pub last_error: Option<String>,
    pub created_at: i64,
}

impl From<TraeAccount> for AccountView {
    fn from(account: TraeAccount) -> Self {
        Self {
            id: account.id,
            label: account.label,
            auth_type: if account.auth_type.is_empty() {
                "jwt".to_string()
            } else {
                account.auth_type
            },
            trae_user_id: account.trae_user_id,
            region: account.region,
            status: account.status,
            last_error: account.last_error,
            created_at: account.created_at,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct TaskView {
    pub id: String,
    pub account_id: String,
    pub name: String,
    pub hour: i32,
    pub minute: i32,
    pub cron: String,
    pub timezone: String,
    pub notify_emails: Vec<String>,
    pub enabled: bool,
    pub next_run_at: i64,
    pub last_run_at: Option<i64>,
    pub created_at: i64,
}

impl From<Task> for TaskView {
    fn from(task: Task) -> Self {
        Self {
            id: task.id,
            account_id: task.account_id,
            name: task.name,
            hour: task.hour,
            minute: task.minute,
            cron: task.cron,
            timezone: task.timezone,
            notify_emails: task.notify_emails,
            enabled: task.enabled,
            next_run_at: task.next_run_at,
            last_run_at: task.last_run_at,
            created_at: task.created_at,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct RunView {
    pub id: String,
    pub task_id: String,
    pub task_name: String,
    pub account_label: String,
    pub status: String,
    pub message: String,
    pub credits: Option<f64>,
    pub balance: Option<f64>,
    pub email_status: String,
    pub started_at: i64,
    pub finished_at: i64,
}

impl From<TaskRun> for RunView {
    fn from(run: TaskRun) -> Self {
        Self {
            id: run.id,
            task_id: run.task_id,
            task_name: run.task_name,
            account_label: run.account_label,
            status: run.status,
            message: run.message,
            credits: run.credits,
            balance: run.balance,
            email_status: run.email_status,
            started_at: run.started_at,
            finished_at: run.finished_at,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SsoUser {
    pub sub: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Deserialize)]
pub struct SsoCallbackInput {
    pub code: String,
    pub code_verifier: String,
}

#[derive(Debug, Deserialize)]
pub struct SsoRefreshInput {
    pub refresh_token: String,
}

#[derive(Debug, Serialize)]
pub struct SsoConfigResponse {
    pub issuer: String,
    pub client_id: String,
    pub redirect_uri: String,
}

/// 返回给前端的门户令牌（前端仅保存在内存，不落 localStorage）。
#[derive(Debug, Serialize)]
pub struct AuthResponse {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in: i64,
    pub email: String,
    pub name: String,
    pub sub: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditOutbox {
    #[serde(rename = "_id")]
    pub id: String,
    pub payload: serde_json::Value,
    pub status: String,
    pub attempts: i32,
    pub next_retry_at: i64,
    #[serde(default)]
    pub last_error: Option<String>,
    pub created_at: i64,
    #[serde(default)]
    pub sent_at: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct AccountInput {
    pub label: String,
    /// JWT 或浏览器 Cookie 原文，取决于 auth_type。
    pub token: String,
    #[serde(default)]
    pub device_id: String,
    #[serde(default)]
    pub auth_type: String,
    pub trae_user_id: Option<String>,
    pub region: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct TaskInput {
    pub account_id: String,
    pub name: String,
    pub hour: i32,
    pub minute: i32,
    pub timezone: String,
    #[serde(default)]
    pub notify_emails: Vec<String>,
    pub enabled: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct ToggleInput {
    pub enabled: bool,
}

use reqwest::header::{
    HeaderMap, HeaderValue, AUTHORIZATION, CONTENT_TYPE, COOKIE, ORIGIN, REFERER, USER_AGENT,
};
use serde_json::{json, Value};

#[derive(Debug, Clone)]
pub struct Credential {
    /// JWT token 或浏览器 Cookie 原文。
    pub token: String,
    pub device_id: String,
    /// jwt（默认）或 cookie。
    pub auth_type: String,
    pub user_id: Option<String>,
    pub region: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum TraeError {
    #[error("登录态已失效，请重新登录并更新 token")]
    Unauthorized,
    #[error("接口返回错误 code={code}: {message}")]
    Business { code: i64, message: String },
    #[error("网络请求失败: {0}")]
    Network(String),
    #[error("响应解析失败: {0}")]
    Parse(String),
}

#[derive(Debug, Clone, Default)]
pub struct CheckinOutcome {
    pub already_checked: bool,
    pub disabled: bool,
    pub reward: Option<f64>,
    pub balance: Option<f64>,
}

pub struct TraeClient {
    http: reqwest::Client,
    base: String,
}

impl TraeClient {
    pub fn new(base: &str) -> anyhow::Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(25))
            .build()?;
        Ok(Self {
            http,
            base: base.trim_end_matches('/').to_string(),
        })
    }

    fn headers(&self, credential: &Credential) -> Result<HeaderMap, TraeError> {
        let mut headers = HeaderMap::new();
        let cookie_mode = credential.auth_type == "cookie";
        if cookie_mode {
            headers.insert(
                COOKIE,
                HeaderValue::from_str(&credential.token)
                    .map_err(|error| TraeError::Parse(error.to_string()))?,
            );
            headers.insert(ORIGIN, HeaderValue::from_static("https://www.trae.cn"));
            headers.insert(REFERER, HeaderValue::from_static("https://www.trae.cn/"));
            headers.insert(
                USER_AGENT,
                HeaderValue::from_static(
                    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
                     (KHTML, like Gecko) Chrome/158.0.0.0 Safari/537.36",
                ),
            );
        } else {
            let auth = HeaderValue::from_str(&format!("Cloud-IDE-JWT {}", credential.token))
                .map_err(|error| TraeError::Parse(error.to_string()))?;
            headers.insert(AUTHORIZATION, auth);
            headers.insert(
                USER_AGENT,
                HeaderValue::from_static("trae-checkin-server/0.1"),
            );
        }
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        if !credential.device_id.is_empty() {
            let device = HeaderValue::from_str(&credential.device_id)
                .map_err(|error| TraeError::Parse(error.to_string()))?;
            headers.insert("x-device-id", device);
        }
        if let Some(user_id) = &credential.user_id {
            if let Ok(value) = HeaderValue::from_str(user_id) {
                headers.insert("x-user-id", value);
            }
        }
        if let Some(region) = &credential.region {
            if let Ok(value) = HeaderValue::from_str(region) {
                headers.insert("X-User-Region", value);
            }
        }
        Ok(headers)
    }

    async fn post(
        &self,
        path: &str,
        credential: &Credential,
        body: Value,
    ) -> Result<Value, TraeError> {
        let response = self
            .http
            .post(format!("{}{}", self.base, path))
            .headers(self.headers(credential)?)
            .json(&body)
            .send()
            .await
            .map_err(|error| TraeError::Network(error.to_string()))?;

        if response.status() == reqwest::StatusCode::UNAUTHORIZED
            || response.status() == reqwest::StatusCode::FORBIDDEN
        {
            return Err(TraeError::Unauthorized);
        }

        let status = response.status();
        let text = response
            .text()
            .await
            .map_err(|error| TraeError::Network(error.to_string()))?;

        let value: Value = serde_json::from_str(&text).map_err(|_| {
            TraeError::Parse(format!(
                "HTTP {} 返回非 JSON：{}",
                status,
                text.chars().take(200).collect::<String>()
            ))
        })?;

        if !status.is_success() {
            return Err(TraeError::Parse(format!(
                "HTTP {}：{}",
                status,
                value.to_string().chars().take(200).collect::<String>()
            )));
        }
        Ok(value)
    }

    fn business_error(value: &Value) -> Option<TraeError> {
        let code = value.get("code").and_then(Value::as_i64).unwrap_or(0);
        if code == 0 {
            return None;
        }
        let message = value
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("unknown error")
            .to_string();
        Some(TraeError::Business { code, message })
    }

    pub async fn check_in(&self, credential: &Credential) -> Result<CheckinOutcome, TraeError> {
        let status = self
            .post(
                "/trae/api/v2/ug/checkin_credits/status",
                credential,
                json!({"req_source": 1}),
            )
            .await?;

        if let Some(error) = Self::business_error(&status) {
            return Err(error);
        }
        if status.get("enable").and_then(Value::as_bool) == Some(false) {
            return Ok(CheckinOutcome {
                already_checked: false,
                disabled: true,
                reward: None,
                balance: self.balance(credential).await,
            });
        }

        let checked = status
            .get("checked_in")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let credits = status.get("credits").and_then(Value::as_f64);
        let extra = status.get("extra_credits").and_then(Value::as_f64);
        let reward = match (credits, extra) {
            (Some(base), Some(bonus)) => Some(base + bonus),
            (Some(base), None) => Some(base),
            _ => None,
        };

        if !checked {
            let claim = self
                .post(
                    "/trae/api/v2/ug/checkin_credits/claim",
                    credential,
                    json!({"req_source": 1}),
                )
                .await?;
            if let Some(error) = Self::business_error(&claim) {
                return Err(error);
            }
        }

        Ok(CheckinOutcome {
            already_checked: checked,
            disabled: false,
            reward,
            balance: self.balance(credential).await,
        })
    }

    async fn balance(&self, credential: &Credential) -> Option<f64> {
        let usage = self
            .post(
                "/trae/api/v2/pay/ide_user_ent_usage",
                credential,
                json!({"require_usage": true, "req_source": 1}),
            )
            .await
            .ok()?;
        let summary = usage.get("usage_summary")?;
        let total = summary.get("total_amount")?.as_f64()?;
        let used = summary.get("consumed_amount")?.as_f64()?;
        Some(total - used)
    }
}

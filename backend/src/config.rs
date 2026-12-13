use anyhow::{anyhow, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use std::env;

#[derive(Clone, Debug)]
pub struct Config {
    pub bind_addr: String,
    pub mongodb_uri: String,
    pub mongodb_db: String,
    pub jwt_secret: String,
    pub jwt_ttl_hours: i64,
    pub credential_key: [u8; 32],
    pub cors_origin: Option<String>,
    pub trae_api_base: String,
    pub scheduler_tick_seconds: u64,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub smtp_username: String,
    pub smtp_password: String,
    pub smtp_from: String,
    pub smtp_tls: bool,
    pub sso_issuer: String,
    pub sso_client_id: String,
    pub sso_client_secret: String,
    pub sso_redirect_uri: String,
}

fn required(name: &str) -> Result<String> {
    env::var(name)
        .with_context(|| format!("缺少环境变量 {name}"))
        .map(|value| value.trim().to_string())
}

fn optional(name: &str, default: &str) -> String {
    env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| default.to_string())
}

fn parse_key(raw: &str) -> Result<[u8; 32]> {
    let bytes = STANDARD
        .decode(raw)
        .context("CREDENTIAL_ENC_KEY 不是合法的 base64")?;
    if bytes.len() != 32 {
        return Err(anyhow!(
            "CREDENTIAL_ENC_KEY 必须是 32 字节，当前为 {} 字节。可用 openssl rand -base64 32 生成",
            bytes.len()
        ));
    }
    let mut key = [0u8; 32];
    key.copy_from_slice(&bytes);
    Ok(key)
}

impl Config {
    pub fn from_env() -> Result<Self> {
        let credential_raw = required("CREDENTIAL_ENC_KEY")?;
        let smtp_from = optional("SMTP_FROM", "Trae Check-in <no-reply@example.com>");
        let smtp_port = optional("SMTP_PORT", "587")
            .parse::<u16>()
            .context("SMTP_PORT 必须是数字")?;
        let scheduler_tick_seconds = optional("SCHEDULER_TICK_SECONDS", "15")
            .parse::<u64>()
            .context("SCHEDULER_TICK_SECONDS 必须是数字")?
            .max(5);
        let jwt_ttl_hours = optional("JWT_TTL_HOURS", "168")
            .parse::<i64>()
            .context("JWT_TTL_HOURS 必须是数字")?;

        Ok(Self {
            bind_addr: optional("BIND_ADDR", "0.0.0.0:8080"),
            mongodb_uri: optional("MONGODB_URI", "mongodb://localhost:27017"),
            mongodb_db: optional("MONGODB_DB", "trae_checkin"),
            jwt_secret: required("JWT_SECRET")?,
            jwt_ttl_hours,
            credential_key: parse_key(&credential_raw)?,
            cors_origin: env::var("CORS_ORIGIN")
                .ok()
                .filter(|v| !v.trim().is_empty()),
            trae_api_base: optional("TRAE_API_BASE", "https://api.trae.cn"),
            scheduler_tick_seconds,
            smtp_host: optional("SMTP_HOST", ""),
            smtp_port,
            smtp_username: optional("SMTP_USERNAME", ""),
            smtp_password: optional("SMTP_PASSWORD", ""),
            smtp_from,
            smtp_tls: optional("SMTP_TLS", "true") != "false",
            sso_issuer: required("SSO_ISSUER")?.trim_end_matches('/').to_string(),
            sso_client_id: required("SSO_CLIENT_ID")?,
            sso_client_secret: required("SSO_CLIENT_SECRET")?,
            sso_redirect_uri: optional(
                "SSO_REDIRECT_URI",
                "http://localhost:5173/auth/callback",
            ),
        })
    }
}

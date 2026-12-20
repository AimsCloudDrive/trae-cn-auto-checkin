use crate::audit::{self, AuditEvent};
use crate::crypto;
use crate::models::{now_ms, Task, TaskRun, TraeAccount};
use crate::state::AppState;
use crate::trae::{Credential, TraeError};
use chrono::{TimeZone, Utc};
use chrono_tz::Tz;
use cron::Schedule;
use futures::TryStreamExt;
use mongodb::bson::{doc, Bson};
use mongodb::Collection;
use std::str::FromStr;
use std::time::Duration;
use tokio::time::interval;
use uuid::Uuid;

pub fn build_cron(hour: i32, minute: i32) -> Result<String, String> {
    if !(0..=23).contains(&hour) {
        return Err("小时必须在 0-23 之间".to_string());
    }
    if !(0..=59).contains(&minute) {
        return Err("分钟必须在 0-59 之间".to_string());
    }
    Ok(format!("0 {minute} {hour} * * *"))
}

pub fn validate_timezone(timezone: &str) -> bool {
    timezone.parse::<Tz>().is_ok()
}

pub fn next_run_at(cron: &str, timezone: &str, after_ms: i64) -> Result<i64, String> {
    let tz: Tz = timezone
        .parse()
        .map_err(|_| format!("无效的时区：{timezone}"))?;
    let schedule = Schedule::from_str(cron).map_err(|error| format!("无效的 cron：{error}"))?;
    let after = Utc
        .timestamp_millis_opt(after_ms)
        .single()
        .ok_or_else(|| "无效的时间戳".to_string())?;
    let local = after.with_timezone(&tz);
    schedule
        .after(&local)
        .next()
        .map(|next| next.timestamp_millis())
        .ok_or_else(|| "cron 没有下一次执行时间".to_string())
}

pub async fn run(state: AppState) {
    let tick = state.cfg.scheduler_tick_seconds;
    let mut ticker = interval(Duration::from_secs(tick));
    tracing::info!(tick_seconds = tick, "调度器已启动");
    loop {
        ticker.tick().await;
        if let Err(error) = scan(&state).await {
            tracing::error!(error = %error, "调度扫描失败");
        }
    }
}

async fn scan(state: &AppState) -> anyhow::Result<()> {
    let tasks: Collection<Task> = state.db.collection("tasks");
    let now = now_ms();
    let filter = doc! {
        "$and": [
            {
                "$or": [
                    { "enabled": true, "next_run_at": { "$lte": now } },
                    { "force_run": true }
                ]
            },
            {
                "$or": [
                    { "locked_until": Bson::Null },
                    { "locked_until": { "$lte": now } }
                ]
            }
        ]
    };

    let mut cursor = tasks.find(filter).limit(20).await?;
    while let Some(task) = cursor.try_next().await? {
        let claimed = tasks
            .find_one_and_update(
                doc! {
                    "_id": &task.id,
                    "$and": [
                        {
                            "$or": [
                                { "enabled": true, "next_run_at": { "$lte": now } },
                                { "force_run": true }
                            ]
                        },
                        {
                            "$or": [
                                { "locked_until": Bson::Null },
                                { "locked_until": { "$lte": now } }
                            ]
                        }
                    ]
                },
                doc! { "$set": { "locked_until": now + 300_000 } },
            )
            .await?;

        if claimed.is_none() {
            continue;
        }

        let state = state.clone();
        tokio::spawn(async move {
            if let Err(error) = execute(state, task).await {
                tracing::error!(error = %error, "任务执行失败");
            }
        });
    }
    Ok(())
}

async fn execute(state: AppState, task: Task) -> anyhow::Result<()> {
    let accounts: Collection<TraeAccount> = state.db.collection("accounts");
    let runs: Collection<TaskRun> = state.db.collection("task_runs");
    let tasks: Collection<Task> = state.db.collection("tasks");

    let started_at = now_ms();
    let account = accounts
        .find_one(doc! { "_id": &task.account_id, "user_id": &task.user_id })
        .await?;

    let mut status = "failed";
    let message;
    let mut credits = None;
    let mut balance = None;
    let mut account_label = "账号已删除".to_string();

    match account {
        None => {
            message = "账号不存在或已被删除".to_string();
        }
        Some(account) => {
            account_label = account.label.clone();
            let decrypted = crypto::decrypt(&state.cfg.credential_key, &account.token_enc)
                .and_then(|token| {
                    crypto::decrypt(&state.cfg.credential_key, &account.device_id_enc)
                        .map(|device| (token, device))
                });

            match decrypted {
                Ok((token, device_id)) => {
                    let credential = Credential {
                        token,
                        device_id,
                        auth_type: if account.auth_type.is_empty() {
                            "jwt".to_string()
                        } else {
                            account.auth_type.clone()
                        },
                        user_id: account.trae_user_id.clone(),
                        region: account.region.clone(),
                    };

                    match state.trae.check_in(&credential).await {
                        Ok(outcome) => {
                            if outcome.disabled {
                                status = "skipped";
                                message = "签到活动当前未开放".to_string();
                            } else if outcome.already_checked {
                                status = "already";
                                message = "今日已签到，未重复领取".to_string();
                            } else {
                                status = "success";
                                message = "签到成功".to_string();
                            }
                            credits = outcome.reward;
                            balance = outcome.balance;

                            accounts
                                .update_one(
                                    doc! { "_id": &account.id },
                                    doc! { "$set": {
                                        "status": "active",
                                        "last_error": Bson::Null,
                                        "updated_at": now_ms()
                                    }},
                                )
                                .await?;
                        }
                        Err(TraeError::Unauthorized) => {
                            message = TraeError::Unauthorized.to_string();
                            accounts
                                .update_one(
                                    doc! { "_id": &account.id },
                                    doc! { "$set": {
                                        "status": "expired",
                                        "last_error": &message,
                                        "updated_at": now_ms()
                                    }},
                                )
                                .await?;
                        }
                        Err(error) => {
                            message = error.to_string();
                        }
                    }
                }
                Err(error) => {
                    message = format!("凭据解密失败：{error}");
                }
            }
        }
    }

    let finished_at = now_ms();
    let mut run = TaskRun {
        id: Uuid::new_v4().to_string(),
        user_id: task.user_id.clone(),
        task_id: task.id.clone(),
        task_name: task.name.clone(),
        account_id: task.account_id.clone(),
        account_label: account_label.clone(),
        status: status.to_string(),
        message: message.clone(),
        credits,
        balance,
        email_status: "pending".to_string(),
        started_at,
        finished_at,
    };
    runs.insert_one(&run).await?;

    if !task.notify_emails.is_empty() {
        let subject = format!("[Trae 签到] {} · {}", status_label(status), task.name);
        let body = format!(
            "任务：{}\n账号：{}\n时间：{}\n结果：{}\n说明：{}\n本次奖励：{}\n可用积分：{}\n",
            task.name,
            account_label,
            format_ms(finished_at, &task.timezone),
            status_label(status),
            message,
            credits
                .map(|value| format!("{value:.0}"))
                .unwrap_or_else(|| "-".to_string()),
            balance
                .map(|value| format!("{value:.0}"))
                .unwrap_or_else(|| "-".to_string()),
        );

        let email_status = match state
            .mailer
            .send(&task.notify_emails, &subject, &body)
            .await
        {
            Ok(true) => "sent".to_string(),
            Ok(false) => "logged".to_string(),
            Err(error) => {
                tracing::warn!(error = %error, "邮件发送失败");
                "failed".to_string()
            }
        };
        runs.update_one(
            doc! { "_id": &run.id },
            doc! { "$set": { "email_status": &email_status } },
        )
        .await?;
        run.email_status = email_status;
    } else {
        runs.update_one(
            doc! { "_id": &run.id },
            doc! { "$set": { "email_status": "skipped" } },
        )
        .await?;
    }

    let next = if task.enabled {
        next_run_at(&task.cron, &task.timezone, now_ms()).ok()
    } else {
        None
    };
    let mut set = doc! {
        "last_run_at": finished_at,
        "locked_until": Bson::Null,
        "force_run": false,
        "updated_at": now_ms(),
    };
    if let Some(next) = next {
        set.insert("next_run_at", next);
    } else if task.enabled {
        set.insert("enabled", false);
    }
    tasks
        .update_one(doc! { "_id": &task.id }, doc! { "$set": set })
        .await?;

    if let Some(sso_sub) = audit::sso_sub_for_local_user(&state, &task.user_id).await {
        let outcome = match status {
            "success" | "already" | "skipped" => "success",
            _ => "failure",
        };
        let summary: String = message.chars().take(300).collect();
        let event = AuditEvent::new("task.scheduled_run", outcome)
            .actor("system", Some(sso_sub.clone()))
            .target("task", task.id.clone())
            .detail(serde_json::json!({
                "task_id": task.id,
                "task_name": task.name,
                "run_id": run.id,
                "trigger": "scheduler",
                "status": status,
                "duration_ms": finished_at - started_at,
                "credits": credits,
                "balance": balance,
                "email_status": run.email_status,
                "message": summary,
            }));
        audit::enqueue_best_effort(&state, event).await;

        if !task.notify_emails.is_empty() {
            let notify_outcome = if run.email_status == "failed" {
                "failure"
            } else {
                "success"
            };
            let notify_event = AuditEvent::new("task.notify", notify_outcome)
                .actor("system", Some(sso_sub))
                .target("task", task.id.clone())
                .detail(serde_json::json!({
                    "task_id": task.id,
                    "run_id": run.id,
                    "email_status": run.email_status,
                    "recipient_count": task.notify_emails.len(),
                }));
            audit::enqueue_best_effort(&state, notify_event).await;
        }
    }

    Ok(())
}

fn status_label(status: &str) -> &'static str {
    match status {
        "success" => "签到成功",
        "already" => "今日已签到",
        _ => "签到失败",
    }
}

fn format_ms(ms: i64, timezone: &str) -> String {
    let Some(value) = Utc.timestamp_millis_opt(ms).single() else {
        return ms.to_string();
    };
    match timezone.parse::<Tz>() {
        Ok(tz) => value
            .with_timezone(&tz)
            .format("%Y-%m-%d %H:%M:%S %Z")
            .to_string(),
        Err(_) => value.format("%Y-%m-%d %H:%M:%S UTC").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_run_respects_timezone() {
        let after = Utc
            .with_ymd_and_hms(2026, 12, 14, 0, 0, 0)
            .unwrap()
            .timestamp_millis();
        let next = next_run_at("0 5 9 * * *", "Asia/Shanghai", after).unwrap();
        let expected = Utc
            .with_ymd_and_hms(2026, 12, 14, 1, 5, 0)
            .unwrap()
            .timestamp_millis();
        assert_eq!(next, expected);
    }

    #[test]
    fn rejects_invalid_schedule() {
        assert!(next_run_at("bad", "Asia/Shanghai", now_ms()).is_err());
        assert!(next_run_at("0 0 9 * * *", "Mars/Olympus", now_ms()).is_err());
        assert!(build_cron(24, 0).is_err());
    }
}

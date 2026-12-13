#!/usr/bin/env python3
"""Trae CN 每日签到（仅限本人单账号自用）。

流程：查询签到状态 -> 未签到则领取 -> 查询可用积分 -> 可选通知。

凭据来源（按优先级）：
  1. 环境变量：TRAE_TOKEN + TRAE_DEVICE_ID（TRAE_USER_ID、TRAE_REGION 可选）
  2. 凭据命令：TRAE_CRED_CMD，每次运行都会执行，stdout 输出 JSON
     {"token": "...", "device_id": "...", "user_id": "...", "region": "cn"}
     推荐用它从客户端读取最新登录态，避免存静态 token
  3. 文件：~/.config/trae-checkin/credentials.json，字段同上

用法：
  python3 trae_checkin.py            # 签到
  python3 trae_checkin.py --dry-run  # 只看状态，不领取

可选环境变量：
  TRAE_WEBHOOK   企业微信机器人 Webhook，用于成功/失败通知
  TRAE_CRED_FILE 自定义凭据文件路径
"""

import json
import os
import random
import subprocess
import sys
import time
import urllib.error
import urllib.request
from datetime import datetime, timedelta, timezone
from pathlib import Path

BASE = "https://api.trae.cn"
STATUS_URL = f"{BASE}/trae/api/v2/ug/checkin_credits/status"
CLAIM_URL = f"{BASE}/trae/api/v2/ug/checkin_credits/claim"
USAGE_URL = f"{BASE}/trae/api/v2/pay/ide_user_ent_usage"

CST = timezone(timedelta(hours=8))
RETRYABLE_CODES = {9074, 429}


class CredentialError(RuntimeError):
    """登录态缺失或失效。"""


def log(message):
    print(f"[{datetime.now(CST):%Y-%m-%d %H:%M:%S}] {message}", flush=True)


def run_credential_command(command):
    """执行用户提供的取凭据命令，要求 stdout 输出 JSON 对象。"""
    try:
        completed = subprocess.run(
            command, shell=True, capture_output=True, text=True, timeout=30
        )
    except subprocess.TimeoutExpired as exc:
        raise CredentialError("凭据命令超时（30s）") from exc

    if completed.returncode != 0:
        detail = (completed.stderr or completed.stdout).strip()[:200]
        raise CredentialError(
            f"凭据命令失败（exit {completed.returncode}）：{detail}"
        )
    try:
        data = json.loads(completed.stdout)
    except ValueError as exc:
        raise CredentialError("凭据命令输出不是合法 JSON") from exc
    if not isinstance(data, dict):
        raise CredentialError("凭据命令输出必须是 JSON 对象")
    return data


def load_credentials():
    token = os.environ.get("TRAE_TOKEN", "").strip()
    device = os.environ.get("TRAE_DEVICE_ID", "").strip()
    uid = os.environ.get("TRAE_USER_ID", "").strip()
    region = os.environ.get("TRAE_REGION", "").strip()

    if not (token and device):
        command = os.environ.get("TRAE_CRED_CMD", "").strip()
        if command:
            data = run_credential_command(command)
        else:
            path = Path(
                os.environ.get(
                    "TRAE_CRED_FILE", "~/.config/trae-checkin/credentials.json"
                )
            ).expanduser()
            if not path.exists():
                raise CredentialError(
                    "未找到凭据：请设置 TRAE_TOKEN/TRAE_DEVICE_ID、"
                    f"TRAE_CRED_CMD，或创建 {path}"
                )
            data = json.loads(path.read_text(encoding="utf-8"))

        token = token or str(data.get("token", "")).strip()
        device = device or str(data.get("device_id", "")).strip()
        uid = uid or str(data.get("user_id", "")).strip()
        region = region or str(data.get("region", "")).strip()

    if not token or not device:
        raise CredentialError("凭据不完整：token 与 device_id 均为必填")
    return token, device, uid, region


def build_headers(token, device, uid, region):
    headers = {
        "Authorization": f"Cloud-IDE-JWT {token}",
        "Content-Type": "application/json",
        "x-device-id": device,
        "User-Agent": "trae-checkin/1.0",
    }
    if uid:
        headers["x-user-id"] = uid
    if region:
        headers["X-User-Region"] = region
    return headers


def post_json(url, headers, payload, timeout=20):
    request = urllib.request.Request(
        url,
        data=json.dumps(payload).encode("utf-8"),
        headers=headers,
        method="POST",
    )
    try:
        with urllib.request.urlopen(request, timeout=timeout) as response:
            return json.loads(response.read().decode("utf-8"))
    except urllib.error.HTTPError as exc:
        if exc.code in (401, 403):
            raise CredentialError(
                f"HTTP {exc.code}：登录态失效，请重新登录客户端并更新凭据"
            ) from exc
        body = exc.read().decode("utf-8", "replace")
        try:
            return json.loads(body)
        except ValueError:
            raise RuntimeError(f"HTTP {exc.code}: {body[:200]}") from exc


def call(url, headers, payload, attempts=3):
    """调用接口；限流码藏在 HTTP 200 的 body 里，需要单独判断。"""
    last = None
    for index in range(1, attempts + 1):
        try:
            data = post_json(url, headers, payload)
        except (urllib.error.URLError, TimeoutError) as exc:
            last = {"code": -1, "message": str(exc)}
        else:
            code = data.get("code")
            if code in (0, None):
                return data
            last = data
            if code not in RETRYABLE_CODES:
                return data
        if index < attempts:
            delay = 5 * index + random.uniform(0, 2)
            log(f"第 {index} 次失败：{last}，{delay:.0f}s 后重试")
            time.sleep(delay)
    return last or {}


def get_balance(headers):
    data = call(USAGE_URL, headers, {"require_usage": True, "req_source": 1}, attempts=2)
    summary = data.get("usage_summary") or {}
    total = summary.get("total_amount")
    used = summary.get("consumed_amount")
    if isinstance(total, (int, float)) and isinstance(used, (int, float)):
        return total - used
    return None


def notify(text):
    url = os.environ.get("TRAE_WEBHOOK", "").strip()
    if not url:
        return
    try:
        post_json(
            url,
            {"Content-Type": "application/json"},
            {"msgtype": "text", "text": {"content": text}},
            timeout=10,
        )
    except Exception as exc:  # 通知失败不影响签到结果
        log(f"通知发送失败：{exc}")


def main():
    dry_run = "--dry-run" in sys.argv[1:]

    try:
        token, device, uid, region = load_credentials()
    except (CredentialError, ValueError, OSError) as exc:
        log(f"凭据错误：{exc}")
        return 1

    headers = build_headers(token, device, uid, region)

    try:
        status = call(STATUS_URL, headers, {"req_source": 1})
    except (CredentialError, RuntimeError) as exc:
        log(f"查询签到状态失败：{exc}")
        return 1

    if status.get("code") not in (0, None):
        log(
            f"查询签到状态失败：code={status.get('code')} "
            f"message={status.get('message')}"
        )
        return 1

    if status.get("enable") is False:
        log("签到活动当前未开放（enable=false），退出")
        return 0

    checked = bool(status.get("checked_in"))
    reward = status.get("credits")
    extra = status.get("extra_credits")
    total = None
    if isinstance(reward, (int, float)) and isinstance(extra, (int, float)):
        total = reward + extra

    if checked:
        log(f"今日已签到，无需重复领取（当前展示奖励：{total if total is not None else reward}）")
        balance = get_balance(headers)
        if balance is not None:
            log(f"可用积分：{balance}")
        return 0

    log(
        f"今日未签到，待领取奖励：{total if total is not None else reward}"
        f"（基础 {reward} + 加成 {extra}）"
    )
    if dry_run:
        log("dry-run：不执行领取")
        return 0

    try:
        claim = call(CLAIM_URL, headers, {"req_source": 1})
    except (CredentialError, RuntimeError) as exc:
        log(f"领取失败：{exc}")
        notify(f"Trae 签到失败：{exc}")
        return 1

    if claim.get("code") not in (0, None):
        log(f"领取失败：code={claim.get('code')} message={claim.get('message')}")
        notify(f"Trae 签到失败：code={claim.get('code')} {claim.get('message')}")
        return 1

    balance = get_balance(headers)
    result = f"签到成功，本次奖励 {total if total is not None else reward} 积分"
    if balance is not None:
        result += f"，可用积分 {balance}"
    log(result)
    notify(f"Trae {result}")
    return 0


if __name__ == "__main__":
    sys.exit(main())

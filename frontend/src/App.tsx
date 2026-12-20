import { FormEvent, useCallback, useEffect, useRef, useState } from "react";
import {
  api,
  ApiError,
  clearTokens,
  hasTokens,
  setTokensFromResponse,
} from "./api";
import { sha256 } from "./sha256";
import type { Account, Run, Task } from "./types";

const TIMEZONES = [
  "Asia/Shanghai",
  "Asia/Tokyo",
  "Asia/Singapore",
  "Europe/London",
  "America/New_York",
  "UTC",
];

function pad(value: number): string {
  return String(value).padStart(2, "0");
}

function formatTime(ms?: number | null): string {
  if (!ms) return "-";
  return new Date(ms).toLocaleString("zh-CN", { hour12: false });
}

function formatBalance(value: number | null): string {
  if (value === null || !Number.isFinite(value)) return "-";
  return value.toFixed(2);
}

function statusText(status: string): string {
  if (status === "success") return "签到成功";
  if (status === "already") return "今日已签到";
  if (status === "skipped") return "活动未开放";
  if (status === "failed") return "失败";
  return status;
}

function emailText(status: string): string {
  if (status === "sent") return "已发送";
  if (status === "logged") return "仅日志";
  if (status === "skipped") return "未配置";
  if (status === "failed") return "失败";
  return status;
}

const SSO_VERIFIER_KEY = "trae_checkin_sso_verifier";
const SSO_STATE_KEY = "trae_checkin_sso_state";

// Trae CN 客户端 storage.json 的默认位置，用于「自动获取」提示
const TRAE_STORAGE_PATH = "%APPDATA%\\Trae CN\\User\\globalStorage\\storage.json";

function isWindowsPlatform(): boolean {
  if (typeof navigator === "undefined") return false;
  const nav = navigator as Navigator & { userAgentData?: { platform?: string } };
  const hint = `${nav.userAgentData?.platform ?? ""} ${nav.platform ?? ""} ${nav.userAgent ?? ""}`.toLowerCase();
  return hint.includes("win");
}

function base64Url(bytes: Uint8Array): string {
  let binary = "";
  bytes.forEach((byte) => {
    binary += String.fromCharCode(byte);
  });
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

async function sha256Digest(data: Uint8Array): Promise<Uint8Array> {
  const subtle = globalThis.crypto?.subtle;
  if (subtle) {
    return new Uint8Array(await subtle.digest("SHA-256", data.buffer as ArrayBuffer));
  }
  return sha256(data);
}

async function createPkce(): Promise<{ verifier: string; challenge: string }> {
  const verifier = base64Url(crypto.getRandomValues(new Uint8Array(32)));
  const digest = await sha256Digest(new TextEncoder().encode(verifier));
  return { verifier, challenge: base64Url(digest) };
}

export default function App() {
  const [authed, setAuthed] = useState(hasTokens());
  const [loading, setLoading] = useState(hasTokens());
  const [email, setEmail] = useState("");
  const [denied, setDenied] = useState(false);

  const [ssoBusy, setSsoBusy] = useState(false);
  const [authError, setAuthError] = useState("");
  const [callbackState, setCallbackState] = useState<"idle" | "running" | "failed">(
    window.location.pathname === "/auth/callback" ? "running" : "idle",
  );
  const callbackStarted = useRef(false);
  const autoLoginStarted = useRef(false);
  const loggingOutRef = useRef(false);

  const [accounts, setAccounts] = useState<Account[]>([]);
  const [tasks, setTasks] = useState<Task[]>([]);
  const [runs, setRuns] = useState<Run[]>([]);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");

  const [accLabel, setAccLabel] = useState("");
  const [accAuthType] = useState<"jwt">("jwt");
  const [accToken, setAccToken] = useState("");
  const [accDevice, setAccDevice] = useState("");
  const [accTraeUser, setAccTraeUser] = useState("");
  const [accRegion, setAccRegion] = useState("cn");
  const [accBusy, setAccBusy] = useState(false);
  const [autoFilling, setAutoFilling] = useState(false);
  const [isWindows] = useState(isWindowsPlatform);
  const fileInput = useRef<HTMLInputElement>(null);

  const [taskName, setTaskName] = useState("每日签到");
  const [taskAccount, setTaskAccount] = useState("");
  const [taskTime, setTaskTime] = useState("09:05");
  const [taskTimezone, setTaskTimezone] = useState("Asia/Shanghai");
  const [taskEmails, setTaskEmails] = useState("");
  const [taskBusy, setTaskBusy] = useState(false);

  const flash = useCallback((message: string) => {
    setNotice(message);
    window.setTimeout(() => setNotice(""), 3200);
  }, []);

  const handleAuthError = useCallback((err: unknown) => {
    if (err instanceof ApiError) {
      if (err.code === "access_denied" || err.status === 403) {
        setDenied(true);
        setAuthError(err.message || "当前账号未开通签到应用访问权限");
        return;
      }
      if (err.status === 401) {
        clearTokens();
        setAuthed(false);
        return;
      }
    }
    setError((err as Error).message);
  }, []);

  const clearLocal = useCallback(() => {
    clearTokens();
    setAuthed(false);
    setEmail("");
    setAccounts([]);
    setTasks([]);
    setRuns([]);
  }, []);

  const ssoLogout = useCallback(async () => {
    loggingOutRef.current = true;
    clearLocal();
    try {
      const config = await api.ssoConfig();
      const target = `${config.issuer}/oauth/logout?client_id=${encodeURIComponent(
        config.client_id,
      )}&post_logout_redirect_uri=${encodeURIComponent(window.location.origin)}`;
      window.location.assign(target);
    } catch {
      loggingOutRef.current = false;
      setAuthError("已退出登录");
    }
  }, [clearLocal]);

  async function startSsoLogin() {
    setAuthError("");
    setSsoBusy(true);
    try {
      const config = await api.ssoConfig();
      const { verifier, challenge } = await createPkce();
      const state = base64Url(crypto.getRandomValues(new Uint8Array(16)));
      sessionStorage.setItem(SSO_VERIFIER_KEY, verifier);
      sessionStorage.setItem(SSO_STATE_KEY, state);

      const params = new URLSearchParams({
        response_type: "code",
        client_id: config.client_id,
        redirect_uri: config.redirect_uri,
        state,
        code_challenge: challenge,
        code_challenge_method: "S256",
      });
      window.location.assign(`${config.issuer}/oauth/authorize?${params.toString()}`);
    } catch (err) {
      autoLoginStarted.current = false;
      setAuthError((err as Error).message);
      setSsoBusy(false);
    }
  }

  async function goPortal() {
    try {
      const config = await api.ssoConfig();
      window.location.assign(config.issuer);
    } catch (err) {
      setAuthError((err as Error).message);
    }
  }

  useEffect(() => {
    if (window.location.pathname !== "/auth/callback") return;
    if (callbackStarted.current) return;
    callbackStarted.current = true;
    setCallbackState("running");

    const params = new URLSearchParams(window.location.search);
    const oauthError = params.get("error") ?? "";
    const code = params.get("code") ?? "";
    const returnedState = params.get("state") ?? "";
    const verifier = sessionStorage.getItem(SSO_VERIFIER_KEY) ?? "";
    const expectedState = sessionStorage.getItem(SSO_STATE_KEY) ?? "";
    sessionStorage.removeItem(SSO_VERIFIER_KEY);
    sessionStorage.removeItem(SSO_STATE_KEY);
    window.history.replaceState({}, "", "/");

    if (oauthError === "access_denied") {
      setDenied(true);
      setAuthError("当前账号未开通 Trae 签到应用访问权限");
      setCallbackState("failed");
      return;
    }
    if (!code || !verifier || !expectedState || returnedState !== expectedState) {
      setAuthError("登录回调参数无效，请重新登录");
      setCallbackState("failed");
      return;
    }

    (async () => {
      try {
        const result = await api.ssoCallback(code, verifier);
        setTokensFromResponse(result);
        autoLoginStarted.current = false;
        setEmail(result.email || result.name || result.sub);
        setAuthed(true);
        setLoading(true);
        setCallbackState("idle");
      } catch (err) {
        setAuthError((err as Error).message);
        setCallbackState("failed");
      }
    })();
  }, []);

  useEffect(() => {
    if (authed) {
      autoLoginStarted.current = false;
      return;
    }
    if (callbackState !== "idle") return;
    if (denied || loggingOutRef.current) return;
    if (window.location.pathname === "/auth/callback") return;
    if (autoLoginStarted.current) return;
    autoLoginStarted.current = true;
    void startSsoLogin();
  }, [authed, callbackState, denied]);

  useEffect(() => {
    if (!authed) return;
    let cancelled = false;
    (async () => {
      try {
        const me = await api.me();
        if (cancelled) return;
        setEmail(me.email || me.name || me.sub);
        const [accountList, taskList, runList] = await Promise.all([
          api.accounts(),
          api.tasks(),
          api.runs(),
        ]);
        if (cancelled) return;
        setAccounts(accountList);
        setTasks(taskList);
        setRuns(runList);
      } catch (err) {
        if (!cancelled) handleAuthError(err);
      } finally {
        if (!cancelled) setLoading(false);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [authed, handleAuthError]);

  useEffect(() => {
    if (!authed) return;
    const timer = window.setInterval(() => {
      api
        .runs()
        .then(setRuns)
        .catch(handleAuthError);
    }, 20000);
    return () => window.clearInterval(timer);
  }, [authed, handleAuthError]);

  useEffect(() => {
    if (accounts.length === 0) {
      setTaskAccount("");
      return;
    }
    if (!accounts.some((account) => account.id === taskAccount)) {
      setTaskAccount(accounts[0].id);
    }
  }, [accounts, taskAccount]);

  async function applyStorageFile(file: File) {
    setError("");
    setAutoFilling(true);
    try {
      const { parseStorageJson } = await import("./traeStorage");
      const credentials = await parseStorageJson(await file.text());
      setAccToken(credentials.token);
      setAccTraeUser(credentials.userId);
      setAccRegion(credentials.region);
      if (credentials.deviceId) setAccDevice(credentials.deviceId);
      if (!accLabel.trim()) setAccLabel("主账号");
      flash("已从本地文件读取凭证并填入表单");
    } catch (err) {
      setError(`自动获取失败：${(err as Error).message}`);
    } finally {
      setAutoFilling(false);
    }
  }

  async function openStoragePicker() {
    // 优先使用 File System Access API，可定位到目标文件；不支持时回退普通 file input
    const showPicker = (window as Window & {
      showOpenFilePicker?: (options?: Record<string, unknown>) => Promise<Array<{ getFile: () => Promise<File> }>>;
    }).showOpenFilePicker;
    if (typeof showPicker === "function") {
      try {
        const handles = await showPicker({
          multiple: false,
          types: [{ description: "Trae storage.json", accept: { "application/json": [".json"] } }],
        });
        const handle = handles?.[0];
        if (handle) {
          await applyStorageFile(await handle.getFile());
          return;
        }
      } catch (err) {
        // 用户取消选择时直接返回，其他错误回退到普通文件选择框
        if ((err as Error).name === "AbortError") return;
      }
    }
    fileInput.current?.click();
  }

  function handleAutoFill(event: React.ChangeEvent<HTMLInputElement>) {
    const file = event.target.files?.[0];
    event.target.value = "";
    if (file) void applyStorageFile(file);
  }

  async function handleAccount(event: FormEvent) {
    event.preventDefault();
    setError("");
    setAccBusy(true);
    try {
      const account = await api.createAccount({
        label: accLabel.trim(),
        token: accToken.trim(),
        device_id: accDevice.trim(),
        auth_type: accAuthType,
        trae_user_id: accTraeUser.trim() || undefined,
        region: accRegion.trim() || undefined,
      });
      setAccounts((previous) => [account, ...previous]);
      setAccLabel("");
      setAccToken("");
      setAccDevice("");
      setAccTraeUser("");
      flash("账号已加密保存");
    } catch (err) {
      handleAuthError(err);
    } finally {
      setAccBusy(false);
    }
  }

  async function removeAccount(account: Account) {
    if (!window.confirm(`删除账号「${account.label}」及其任务？`)) return;
    setError("");
    try {
      await api.deleteAccount(account.id);
      setAccounts((previous) => previous.filter((item) => item.id !== account.id));
      setTasks((previous) => previous.filter((item) => item.account_id !== account.id));
      flash("账号已删除");
    } catch (err) {
      handleAuthError(err);
    }
  }

  async function handleTask(event: FormEvent) {
    event.preventDefault();
    const [hour, minute] = taskTime.split(":").map(Number);
    if (Number.isNaN(hour) || Number.isNaN(minute)) {
      setError("执行时间格式不正确");
      return;
    }
    if (!taskAccount) {
      setError("请先添加一个 Trae 账号");
      return;
    }
    setError("");
    setTaskBusy(true);
    try {
      const task = await api.createTask({
        account_id: taskAccount,
        name: taskName.trim(),
        hour,
        minute,
        timezone: taskTimezone,
        notify_emails: taskEmails
          .split(",")
          .map((value) => value.trim())
          .filter(Boolean),
        enabled: true,
      });
      setTasks((previous) => [task, ...previous]);
      flash("任务已创建");
    } catch (err) {
      handleAuthError(err);
    } finally {
      setTaskBusy(false);
    }
  }

  async function toggleTask(task: Task) {
    setError("");
    try {
      const updated = await api.toggleTask(task.id, !task.enabled);
      setTasks((previous) =>
        previous.map((item) => (item.id === updated.id ? updated : item)),
      );
    } catch (err) {
      handleAuthError(err);
    }
  }

  async function runNow(task: Task) {
    setError("");
    try {
      await api.runNow(task.id);
      flash("已加入执行队列，稍后刷新记录");
      window.setTimeout(() => {
        api.runs().then(setRuns).catch(() => undefined);
      }, 16000);
    } catch (err) {
      handleAuthError(err);
    }
  }

  async function removeTask(task: Task) {
    if (!window.confirm(`删除任务「${task.name}」？`)) return;
    setError("");
    try {
      await api.deleteTask(task.id);
      setTasks((previous) => previous.filter((item) => item.id !== task.id));
    } catch (err) {
      handleAuthError(err);
    }
  }

  if (callbackState === "running") {
    return <div className="auth-wrap muted">正在完成统一登录…</div>;
  }

  if (denied) {
    return (
      <div className="auth-wrap">
        <div className="auth-card">
          <h1>Trae 签到控制台</h1>
          <p className="muted">多账号、独立时间、邮件通知</p>
          <div className="alert">{authError || "当前账号未开通 Trae 签到应用访问权限"}</div>
          <p className="muted small">
            请返回 AIMS 统一门户，或联系管理员为当前账号开通签到应用访问权限。
          </p>
          <button type="button" onClick={() => void goPortal()}>
            返回 AIMS 门户
          </button>
        </div>
      </div>
    );
  }

  if (!authed) {
    return (
      <div className="auth-wrap">
        <div className="auth-card">
          <h1>Trae 签到控制台</h1>
          <p className="muted">多账号、独立时间、邮件通知</p>
          {authError && <div className="alert">{authError}</div>}
          <p className="muted small">
            {ssoBusy ? "正在跳转 AIMS 统一门户…" : "使用 AIMS 统一账号登录，无需在此单独注册。"}
          </p>
          <button type="button" onClick={() => void startSsoLogin()} disabled={ssoBusy}>
            {ssoBusy ? "正在跳转…" : "使用统一账号登录"}
          </button>
        </div>
      </div>
    );
  }

  if (loading) {
    return <div className="centered muted">加载中…</div>;
  }

  return (
    <div className="shell">
      <header className="topbar">
        <div>
          <div className="brand">Trae 签到控制台</div>
          <div className="muted small">{email}</div>
        </div>
        <button className="ghost" onClick={() => void ssoLogout()}>
          退出
        </button>
      </header>

      {notice && <div className="toast">{notice}</div>}
      {error && <div className="alert">{error}</div>}

      <div className="columns">
        <section className="panel">
          <div className="panel-head">
            <h2>Trae 账号</h2>
            <span className="muted small">{accounts.length} 个</span>
          </div>

          {accounts.length === 0 ? (
            <p className="empty">先添加一个 Trae 登录态，凭据会在入库前加密。</p>
          ) : (
            <ul className="list">
              {accounts.map((account) => (
                <li key={account.id} className="list-item">
                  <div>
                    <div className="item-title">{account.label}</div>
                    <div className="muted small">
                      {account.trae_user_id || "未填 user id"} · {account.region || "默认 region"}
                    </div>
                    {account.last_error && (
                      <div className="error-text small">{account.last_error}</div>
                    )}
                  </div>
                  <div className="item-actions">
                    <span className={`chip ${account.status === "active" ? "ok" : "bad"}`}>
                      {account.status === "active" ? "有效" : "已失效"}
                    </span>
                    <button className="danger-link" onClick={() => void removeAccount(account)}>
                      删除
                    </button>
                  </div>
                </li>
              ))}
            </ul>
          )}

          <form className="stack" onSubmit={handleAccount}>
            <input
              value={accLabel}
              onChange={(event) => setAccLabel(event.target.value)}
              placeholder="备注名，例如：主账号"
              required
            />
            <div className="auth-row">
              <select value={accAuthType} onChange={() => undefined}>
                <option value="jwt">登录方式：Cloud-IDE-JWT Token</option>
              </select>
              {isWindows && (
                <button
                  type="button"
                  className="link auto-fill"
                  disabled={autoFilling}
                  onClick={() => void openStoragePicker()}
                >
                  {autoFilling ? "读取中…" : "自动获取"}
                </button>
              )}
            </div>
            {isWindows && (
              <div className="auth-hint">
                自动获取请选择 TraeCN 客户端的 <code>{TRAE_STORAGE_PATH}</code>
              </div>
            )}
            <input
              ref={fileInput}
              type="file"
              accept=".json,application/json"
              className="hidden-file"
              onChange={handleAutoFill}
            />
            <textarea
              value={accToken}
              onChange={(event) => setAccToken(event.target.value)}
              placeholder="Cloud-IDE-JWT token"
              rows={3}
              required
            />
            <input
              value={accDevice}
              onChange={(event) => setAccDevice(event.target.value)}
              placeholder="device_id（网页端取不到可留空）"
            />
            <div className="row">
              <input
                value={accTraeUser}
                onChange={(event) => setAccTraeUser(event.target.value)}
                placeholder="Trae user id（可选）"
              />
              <input
                value={accRegion}
                onChange={(event) => setAccRegion(event.target.value)}
                placeholder="region（可选）"
              />
            </div>
            <button type="submit" disabled={accBusy}>
              {accBusy ? "保存中…" : "添加账号"}
            </button>
          </form>
        </section>

        <section className="panel">
          <div className="panel-head">
            <h2>自动任务</h2>
            <span className="muted small">{tasks.filter((task) => task.enabled).length} 个启用</span>
          </div>

          {tasks.length === 0 ? (
            <p className="empty">还没有任务。选择账号和执行时间即可创建。</p>
          ) : (
            <ul className="list">
              {tasks.map((task) => (
                <li key={task.id} className="list-item">
                  <div>
                    <div className="item-title">
                      {task.name}
                      <span className={`chip ${task.enabled ? "ok" : "muted-chip"}`}>
                        {task.enabled ? "启用" : "暂停"}
                      </span>
                    </div>
                    <div className="muted small">
                      每天 {pad(task.hour)}:{pad(task.minute)} · {task.timezone}
                      {" · "}
                      {accounts.find((account) => account.id === task.account_id)?.label ??
                        "账号已删除"}
                    </div>
                    <div className="muted small">
                      下次：{formatTime(task.next_run_at)} · 通知：
                      {task.notify_emails.length > 0
                        ? task.notify_emails.join(", ")
                        : "不发送"}
                    </div>
                  </div>
                  <div className="item-actions">
                    <button className="ghost small" onClick={() => void toggleTask(task)}>
                      {task.enabled ? "暂停" : "启用"}
                    </button>
                    <button className="ghost small" onClick={() => void runNow(task)}>
                      立即执行
                    </button>
                    <button className="danger-link" onClick={() => void removeTask(task)}>
                      删除
                    </button>
                  </div>
                </li>
              ))}
            </ul>
          )}

          <form className="stack" onSubmit={handleTask}>
            <input
              value={taskName}
              onChange={(event) => setTaskName(event.target.value)}
              placeholder="任务名称"
              required
            />
            <select
              value={taskAccount}
              onChange={(event) => setTaskAccount(event.target.value)}
              required
            >
              <option value="">选择 Trae 账号</option>
              {accounts.map((account) => (
                <option key={account.id} value={account.id}>
                  {account.label}
                </option>
              ))}
            </select>
            <div className="row">
              <input
                type="time"
                value={taskTime}
                onChange={(event) => setTaskTime(event.target.value)}
                required
              />
              <select
                value={taskTimezone}
                onChange={(event) => setTaskTimezone(event.target.value)}
              >
                {TIMEZONES.map((zone) => (
                  <option key={zone} value={zone}>
                    {zone}
                  </option>
                ))}
              </select>
            </div>
            <input
              value={taskEmails}
              onChange={(event) => setTaskEmails(event.target.value)}
              placeholder="通知邮箱，逗号分隔（可留空）"
            />
            <button type="submit" disabled={taskBusy}>
              {taskBusy ? "创建中…" : "创建任务"}
            </button>
          </form>
        </section>
      </div>

      <section className="panel">
        <div className="panel-head">
          <h2>执行记录</h2>
          <button
            className="ghost small"
            onClick={() => api.runs().then(setRuns).catch(handleAuthError)}
          >
            刷新
          </button>
        </div>
        {runs.length === 0 ? (
          <p className="empty">还没有执行记录。</p>
        ) : (
          <div className="table-wrap">
            <table className="runs">
              <colgroup>
                <col style={{ width: "152px" }} />
                <col style={{ width: "96px" }} />
                <col style={{ width: "112px" }} />
                <col style={{ width: "100px" }} />
                <col style={{ width: "64px" }} />
                <col style={{ width: "72px" }} />
                <col style={{ width: "80px" }} />
                <col />
              </colgroup>
              <thead>
                <tr>
                  <th>时间</th>
                  <th>任务</th>
                  <th>账号</th>
                  <th>结果</th>
                  <th>奖励</th>
                  <th>余额</th>
                  <th>邮件</th>
                  <th>说明</th>
                </tr>
              </thead>
              <tbody>
                {runs.map((run) => (
                  <tr key={run.id}>
                    <td className="nowrap">{formatTime(run.started_at)}</td>
                    <td className="ellipsis" title={run.task_name}>
                      {run.task_name}
                    </td>
                    <td className="ellipsis" title={run.account_label}>
                      {run.account_label}
                    </td>
                    <td>
                      <span
                        className={`chip ${
                          run.status === "failed"
                            ? "bad"
                            : run.status === "success"
                              ? "ok"
                              : "muted-chip"
                        }`}
                      >
                        {statusText(run.status)}
                      </span>
                    </td>
                    <td>{run.credits ?? "-"}</td>
                    <td>{formatBalance(run.balance)}</td>
                    <td className="muted small nowrap">{emailText(run.email_status)}</td>
                    <td className="muted small ellipsis" title={run.message}>
                      {run.message}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </section>
    </div>
  );
}

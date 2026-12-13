import { FormEvent, useCallback, useEffect, useState } from "react";
import { api, getToken, setToken } from "./api";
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

export default function App() {
  const [token, setTokenValue] = useState(getToken());
  const [ready, setReady] = useState(!token);
  const [email, setEmail] = useState("");

  const [mode, setMode] = useState<"login" | "register">("login");
  const [authEmail, setAuthEmail] = useState("");
  const [authPassword, setAuthPassword] = useState("");
  const [authBusy, setAuthBusy] = useState(false);

  const [accounts, setAccounts] = useState<Account[]>([]);
  const [tasks, setTasks] = useState<Task[]>([]);
  const [runs, setRuns] = useState<Run[]>([]);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");

  const [accLabel, setAccLabel] = useState("");
  const [accToken, setAccToken] = useState("");
  const [accDevice, setAccDevice] = useState("");
  const [accTraeUser, setAccTraeUser] = useState("");
  const [accRegion, setAccRegion] = useState("cn");
  const [accBusy, setAccBusy] = useState(false);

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

  const logout = useCallback(() => {
    setToken("");
    setTokenValue("");
    setEmail("");
    setAccounts([]);
    setTasks([]);
    setRuns([]);
    setReady(true);
  }, []);

  const loadAll = useCallback(async (activeToken: string) => {
    const [accountList, taskList, runList] = await Promise.all([
      api.accounts(activeToken),
      api.tasks(activeToken),
      api.runs(activeToken),
    ]);
    setAccounts(accountList);
    setTasks(taskList);
    setRuns(runList);
  }, []);

  useEffect(() => {
    if (!token) return;
    let cancelled = false;
    (async () => {
      try {
        const me = await api.me(token);
        if (cancelled) return;
        setEmail(me.email);
      } catch {
        if (!cancelled) logout();
        return;
      }
      try {
        await loadAll(token);
      } catch (err) {
        if (!cancelled) setError((err as Error).message);
      } finally {
        if (!cancelled) setReady(true);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [token, loadAll, logout]);

  useEffect(() => {
    if (!token) return;
    const timer = window.setInterval(() => {
      api
        .runs(token)
        .then(setRuns)
        .catch(() => undefined);
    }, 20000);
    return () => window.clearInterval(timer);
  }, [token]);

  useEffect(() => {
    if (accounts.length === 0) {
      setTaskAccount("");
      return;
    }
    if (!accounts.some((account) => account.id === taskAccount)) {
      setTaskAccount(accounts[0].id);
    }
  }, [accounts, taskAccount]);

  async function handleAuth(event: FormEvent) {
    event.preventDefault();
    setError("");
    setAuthBusy(true);
    try {
      const result =
        mode === "login"
          ? await api.login(authEmail, authPassword)
          : await api.register(authEmail, authPassword);
      setReady(false);
      setToken(result.token);
      setTokenValue(result.token);
      setEmail(result.email);
      setAuthPassword("");
    } catch (err) {
      setError((err as Error).message);
    } finally {
      setAuthBusy(false);
    }
  }

  async function handleAccount(event: FormEvent) {
    event.preventDefault();
    if (!token) return;
    setError("");
    setAccBusy(true);
    try {
      const account = await api.createAccount(token, {
        label: accLabel.trim(),
        token: accToken.trim(),
        device_id: accDevice.trim(),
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
      setError((err as Error).message);
    } finally {
      setAccBusy(false);
    }
  }

  async function removeAccount(account: Account) {
    if (!token) return;
    if (!window.confirm(`删除账号「${account.label}」及其任务？`)) return;
    setError("");
    try {
      await api.deleteAccount(token, account.id);
      setAccounts((previous) => previous.filter((item) => item.id !== account.id));
      setTasks((previous) => previous.filter((item) => item.account_id !== account.id));
      flash("账号已删除");
    } catch (err) {
      setError((err as Error).message);
    }
  }

  async function handleTask(event: FormEvent) {
    event.preventDefault();
    if (!token) return;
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
      const task = await api.createTask(token, {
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
      setError((err as Error).message);
    } finally {
      setTaskBusy(false);
    }
  }

  async function toggleTask(task: Task) {
    if (!token) return;
    setError("");
    try {
      const updated = await api.toggleTask(token, task.id, !task.enabled);
      setTasks((previous) =>
        previous.map((item) => (item.id === updated.id ? updated : item)),
      );
    } catch (err) {
      setError((err as Error).message);
    }
  }

  async function runNow(task: Task) {
    if (!token) return;
    setError("");
    try {
      await api.runNow(token, task.id);
      flash("已加入执行队列，稍后刷新记录");
      window.setTimeout(() => {
        api.runs(token).then(setRuns).catch(() => undefined);
      }, 16000);
    } catch (err) {
      setError((err as Error).message);
    }
  }

  async function removeTask(task: Task) {
    if (!token) return;
    if (!window.confirm(`删除任务「${task.name}」？`)) return;
    setError("");
    try {
      await api.deleteTask(token, task.id);
      setTasks((previous) => previous.filter((item) => item.id !== task.id));
    } catch (err) {
      setError((err as Error).message);
    }
  }

  if (!ready) {
    return <div className="centered muted">加载中…</div>;
  }

  if (!token) {
    return (
      <div className="auth-wrap">
        <form className="auth-card" onSubmit={handleAuth}>
          <h1>Trae 签到控制台</h1>
          <p className="muted">多账号、独立时间、邮件通知</p>
          {error && <div className="alert">{error}</div>}
          <label>
            邮箱
            <input
              type="email"
              value={authEmail}
              onChange={(event) => setAuthEmail(event.target.value)}
              placeholder="you@example.com"
              required
            />
          </label>
          <label>
            密码
            <input
              type="password"
              value={authPassword}
              onChange={(event) => setAuthPassword(event.target.value)}
              placeholder={mode === "register" ? "至少 8 位" : "••••••••"}
              minLength={8}
              required
            />
          </label>
          <button type="submit" disabled={authBusy}>
            {authBusy ? "处理中…" : mode === "login" ? "登录" : "注册"}
          </button>
          <button
            type="button"
            className="link"
            onClick={() => {
              setMode(mode === "login" ? "register" : "login");
              setError("");
            }}
          >
            {mode === "login" ? "没有账号？注册" : "已有账号？登录"}
          </button>
        </form>
      </div>
    );
  }

  return (
    <div className="shell">
      <header className="topbar">
        <div>
          <div className="brand">Trae 签到控制台</div>
          <div className="muted small">{email}</div>
        </div>
        <button className="ghost" onClick={logout}>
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
                    <button className="danger-link" onClick={() => removeAccount(account)}>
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
              placeholder="device_id"
              required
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
                    <button className="ghost small" onClick={() => toggleTask(task)}>
                      {task.enabled ? "暂停" : "启用"}
                    </button>
                    <button className="ghost small" onClick={() => runNow(task)}>
                      立即执行
                    </button>
                    <button className="danger-link" onClick={() => removeTask(task)}>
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
            onClick={() => token && api.runs(token).then(setRuns).catch(() => undefined)}
          >
            刷新
          </button>
        </div>
        {runs.length === 0 ? (
          <p className="empty">还没有执行记录。</p>
        ) : (
          <div className="table-wrap">
            <table>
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
                    <td>{run.task_name}</td>
                    <td>{run.account_label}</td>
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
                    <td>{run.balance ?? "-"}</td>
                    <td className="muted small">{emailText(run.email_status)}</td>
                    <td className="muted small">{run.message}</td>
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

import type { Account, AuthResponse, Run, Task } from "./types";

const TOKEN_KEY = "trae_checkin_token";

export function getToken(): string {
  return localStorage.getItem(TOKEN_KEY) ?? "";
}

export function setToken(token: string) {
  if (token) {
    localStorage.setItem(TOKEN_KEY, token);
  } else {
    localStorage.removeItem(TOKEN_KEY);
  }
}

async function request<T>(
  path: string,
  token: string,
  options: RequestInit = {},
): Promise<T> {
  const headers = new Headers(options.headers);
  headers.set("Content-Type", "application/json");
  if (token) {
    headers.set("Authorization", `Bearer ${token}`);
  }

  const response = await fetch(`/api${path}`, { ...options, headers });
  if (response.status === 204) {
    return undefined as T;
  }

  const data = await response.json().catch(() => ({}));
  if (!response.ok) {
    throw new Error(data.error ?? `请求失败（HTTP ${response.status}）`);
  }
  return data as T;
}

export const api = {
  register(email: string, password: string) {
    return request<AuthResponse>("/auth/register", "", {
      method: "POST",
      body: JSON.stringify({ email, password }),
    });
  },
  login(email: string, password: string) {
    return request<AuthResponse>("/auth/login", "", {
      method: "POST",
      body: JSON.stringify({ email, password }),
    });
  },
  me(token: string) {
    return request<{ email: string }>("/auth/me", token);
  },
  accounts(token: string) {
    return request<Account[]>("/accounts", token);
  },
  createAccount(
    token: string,
    payload: {
      label: string;
      token: string;
      device_id: string;
      trae_user_id?: string;
      region?: string;
    },
  ) {
    return request<Account>("/accounts", token, {
      method: "POST",
      body: JSON.stringify(payload),
    });
  },
  deleteAccount(token: string, id: string) {
    return request<{ ok: boolean }>(`/accounts/${id}`, token, {
      method: "DELETE",
    });
  },
  tasks(token: string) {
    return request<Task[]>("/tasks", token);
  },
  createTask(
    token: string,
    payload: {
      account_id: string;
      name: string;
      hour: number;
      minute: number;
      timezone: string;
      notify_emails: string[];
      enabled: boolean;
    },
  ) {
    return request<Task>("/tasks", token, {
      method: "POST",
      body: JSON.stringify(payload),
    });
  },
  toggleTask(token: string, id: string, enabled: boolean) {
    return request<Task>(`/tasks/${id}/toggle`, token, {
      method: "PATCH",
      body: JSON.stringify({ enabled }),
    });
  },
  runNow(token: string, id: string) {
    return request<{ ok: boolean }>(`/tasks/${id}/run-now`, token, {
      method: "POST",
    });
  },
  deleteTask(token: string, id: string) {
    return request<{ ok: boolean }>(`/tasks/${id}`, token, {
      method: "DELETE",
    });
  },
  runs(token: string, limit = 50) {
    return request<Run[]>(`/runs?limit=${limit}`, token);
  },
};

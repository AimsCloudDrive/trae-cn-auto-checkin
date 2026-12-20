import type {
  Account,
  AuthResponse,
  MeResponse,
  Run,
  SsoConfig,
  Task,
} from "./types";

export class ApiError extends Error {
  status: number;
  code?: string;

  constructor(message: string, status: number, code?: string) {
    super(message);
    this.name = "ApiError";
    this.status = status;
    this.code = code;
  }
}

type TokenState = {
  accessToken: string;
  refreshToken: string;
  expiresAt: number;
};

// 令牌只保存在内存，不写入 localStorage / sessionStorage；刷新页面会通过门户会话静默重新授权。
let tokens: TokenState | null = null;

export function hasTokens(): boolean {
  return Boolean(tokens?.accessToken);
}

export function clearTokens() {
  tokens = null;
}

export function setTokensFromResponse(payload: AuthResponse) {
  if (!payload.access_token || !payload.refresh_token) {
    throw new Error("统一登录返回的令牌不完整");
  }
  tokens = {
    accessToken: payload.access_token,
    refreshToken: payload.refresh_token,
    expiresAt: Date.now() + Math.max(payload.expires_in || 900, 60) * 1000,
  };
}

async function parseResponse<T>(response: Response): Promise<T> {
  if (response.status === 204) {
    return undefined as T;
  }
  const data = await response.json().catch(() => ({}));
  if (!response.ok) {
    throw new ApiError(
      data.error ?? `请求失败（HTTP ${response.status}）`,
      response.status,
      typeof data.code === "string" ? data.code : undefined,
    );
  }
  return data as T;
}

async function refreshTokens(): Promise<void> {
  if (!tokens?.refreshToken) {
    clearTokens();
    throw new ApiError("登录已过期，请重新登录", 401, "refresh_failed");
  }
  const response = await fetch("/api/auth/sso/refresh", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ refresh_token: tokens.refreshToken }),
  });
  if (!response.ok) {
    const data = await response.json().catch(() => ({}));
    clearTokens();
    throw new ApiError(
      data.error ?? "登录已过期，请重新登录",
      response.status,
      typeof data.code === "string"
        ? data.code
        : response.status === 403
          ? "access_denied"
          : "refresh_failed",
    );
  }
  const payload = (await response.json()) as AuthResponse;
  setTokensFromResponse(payload);
}

async function request<T>(
  path: string,
  options: RequestInit = {},
  retryOnUnauthorized = true,
): Promise<T> {
  const headers = new Headers(options.headers);
  headers.set("Content-Type", "application/json");
  if (tokens?.accessToken) {
    headers.set("Authorization", `Bearer ${tokens.accessToken}`);
  }

  const response = await fetch(`/api${path}`, { ...options, headers });
  if (response.status === 401 && retryOnUnauthorized && tokens?.refreshToken) {
    try {
      await refreshTokens();
      return await request<T>(path, options, false);
    } catch (error) {
      clearTokens();
      throw error;
    }
  }
  return parseResponse<T>(response);
}

export const api = {
  ssoConfig() {
    return request<SsoConfig>("/auth/sso/config", {}, false);
  },
  ssoCallback(code: string, codeVerifier: string) {
    return request<AuthResponse>(
      "/auth/sso/callback",
      {
        method: "POST",
        body: JSON.stringify({ code, code_verifier: codeVerifier }),
      },
      false,
    );
  },
  me() {
    return request<MeResponse>("/auth/me");
  },
  accounts() {
    return request<Account[]>("/accounts");
  },
  createAccount(payload: {
    label: string;
    token: string;
    device_id: string;
    auth_type: string;
    trae_user_id?: string;
    region?: string;
  }) {
    return request<Account>("/accounts", {
      method: "POST",
      body: JSON.stringify(payload),
    });
  },
  deleteAccount(id: string) {
    return request<{ ok: boolean }>(`/accounts/${id}`, {
      method: "DELETE",
    });
  },
  tasks() {
    return request<Task[]>("/tasks");
  },
  createTask(payload: {
    account_id: string;
    name: string;
    hour: number;
    minute: number;
    timezone: string;
    notify_emails: string[];
    enabled: boolean;
  }) {
    return request<Task>("/tasks", {
      method: "POST",
      body: JSON.stringify(payload),
    });
  },
  toggleTask(id: string, enabled: boolean) {
    return request<Task>(`/tasks/${id}/toggle`, {
      method: "PATCH",
      body: JSON.stringify({ enabled }),
    });
  },
  runNow(id: string) {
    return request<{ ok: boolean }>(`/tasks/${id}/run-now`, {
      method: "POST",
    });
  },
  deleteTask(id: string) {
    return request<{ ok: boolean }>(`/tasks/${id}`, {
      method: "DELETE",
    });
  },
  runs(limit = 50) {
    return request<Run[]>(`/runs?limit=${limit}`);
  },
};

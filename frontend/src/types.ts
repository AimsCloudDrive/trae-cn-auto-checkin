export type Account = {
  id: string;
  label: string;
  auth_type: string;
  trae_user_id: string | null;
  region: string | null;
  status: "active" | "expired" | string;
  last_error: string | null;
  created_at: number;
};

export type Task = {
  id: string;
  account_id: string;
  name: string;
  hour: number;
  minute: number;
  cron: string;
  timezone: string;
  notify_emails: string[];
  enabled: boolean;
  next_run_at: number;
  last_run_at: number | null;
  created_at: number;
};

export type Run = {
  id: string;
  task_id: string;
  task_name: string;
  account_label: string;
  status: "success" | "already" | "failed" | string;
  message: string;
  credits: number | null;
  balance: number | null;
  email_status: string;
  started_at: number;
  finished_at: number;
};

export type AuthResponse = {
  access_token: string;
  refresh_token: string;
  expires_in: number;
  email: string;
  name: string;
  sub: string;
};

export type MeResponse = {
  sub: string;
  email: string;
  name: string | null;
};

export type SsoConfig = {
  issuer: string;
  client_id: string;
  redirect_uri: string;
};

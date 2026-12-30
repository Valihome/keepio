import type {
  ApplyAutoKeepResponse,
  AppSettings,
  AuthStatusResponse,
  BrowseResponse,
  ClearLogsResponse,
  CreateJobInput,
  DryRunResponse,
  HealthResponse,
  IgnoreGroupResponse,
  Job,
  PaginatedActivityLogs,
  PaginatedDuplicateGroups,
  QuarantineBatchDetail,
  QuarantineBatchSummary,
  QuarantineLogItem,
  ResolveGroupResponse,
  RestoreBatchResponse,
  SettingsPatch,
  UpdateJobInput,
} from './types';

import { isTauriRuntime, resolveTauriApiOrigin } from '../utils/tauri';

let apiOrigin = '';
let initPromise: Promise<void> | null = null;

/** Configures the backend origin (e.g. `http://127.0.0.1:54321` in Tauri Desktop mode). */
export function setApiOrigin(origin: string): void {
  apiOrigin = origin.trim().replace(/\/+$/, '');
}

/** Returns the active API v1 base URL (relative `/api/v1` in Web/Docker, absolute in Tauri). */
export function getApiBase(): string {
  return apiOrigin ? `${apiOrigin}/api/v1` : '/api/v1';
}

/**
 * Initializes the API client once at application startup.
 * In Tauri Desktop mode, fetches the dynamically bound embedded backend URL via IPC.
 * In Web/Docker mode, keeps the relative `/api/v1` base URL without touching Tauri APIs.
 */
export function initApiClient(): Promise<void> {
  if (initPromise) return initPromise;
  initPromise = (async () => {
    if (!isTauriRuntime()) return;
    try {
      const origin = await resolveTauriApiOrigin();
      if (origin) {
        setApiOrigin(origin);
      }
    } catch (err) {
      console.error('Failed to resolve Tauri embedded backend URL:', err);
    }
  })();
  return initPromise;
}

let unauthorizedHandler: (() => void) | null = null;

export function setUnauthorizedHandler(handler: (() => void) | null): void {
  unauthorizedHandler = handler;
}

export class ApiError extends Error {
  readonly status: number;

  constructor(status: number, message: string) {
    super(message);
    this.name = 'ApiError';
    this.status = status;
  }
}

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const headers = new Headers(init?.headers);
  if (init?.body && !headers.has('Content-Type')) {
    headers.set('Content-Type', 'application/json');
  }

  const res = await fetch(`${getApiBase()}${path}`, {
    credentials: 'same-origin',
    ...init,
    headers,
  });

  if (!res.ok) {
    let message = `HTTP ${res.status}`;
    try {
      const payload = (await res.json()) as { error?: string };
      if (payload?.error) message = payload.error;
    } catch {
      // fallback to status text
      if (res.statusText) message = `${res.status} ${res.statusText}`;
    }
    if (res.status === 401 && !path.startsWith('/auth/') && unauthorizedHandler) {
      unauthorizedHandler();
    }
    throw new ApiError(res.status, message);
  }

  return (await res.json()) as T;
}

export const api = {
  // Authentication (optional KEEPIO_PASSWORD)
  getAuthStatus: () => request<AuthStatusResponse>('/auth/status'),
  login: (password: string) =>
    request<AuthStatusResponse>('/auth/login', {
      method: 'POST',
      body: JSON.stringify({ password }),
    }),
  logout: () =>
    request<AuthStatusResponse>('/auth/logout', {
      method: 'POST',
    }),

  // System, Filesystem Browse & Settings
  getHealth: () => request<HealthResponse>('/health'),
  browseFs: (path?: string) => {
    const query = new URLSearchParams();
    if (path && path.trim().length > 0) {
      query.set('path', path.trim());
    }
    const qs = query.toString();
    return request<BrowseResponse>(`/fs/browse${qs ? `?${qs}` : ''}`);
  },
  getSettings: () => request<AppSettings>('/settings'),
  patchSettings: (patch: SettingsPatch) =>
    request<AppSettings>('/settings', {
      method: 'PATCH',
      body: JSON.stringify(patch),
    }),

  // Jobs & Scan Control
  listJobs: () => request<{ jobs: Job[] }>('/jobs').then((r) => r.jobs),
  getJob: (id: string) => request<Job>(`/jobs/${encodeURIComponent(id)}`),
  createJob: (input: CreateJobInput) =>
    request<Job>('/jobs', {
      method: 'POST',
      body: JSON.stringify(input),
    }),
  updateJob: (id: string, input: UpdateJobInput) =>
    request<Job>(`/jobs/${encodeURIComponent(id)}`, {
      method: 'PUT',
      body: JSON.stringify(input),
    }),
  deleteJob: (id: string) =>
    request<{ deleted: boolean; id: string }>(`/jobs/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    }),
  startJob: (id: string) =>
    request<{ job_id: string; status: string }>(`/jobs/${encodeURIComponent(id)}/start`, {
      method: 'POST',
    }),
  pauseJob: (id: string) =>
    request<{ job_id: string; status: string }>(`/jobs/${encodeURIComponent(id)}/pause`, {
      method: 'POST',
    }),
  resumeJob: (id: string) =>
    request<{ job_id: string; status: string }>(`/jobs/${encodeURIComponent(id)}/resume`, {
      method: 'POST',
    }),
  cancelJob: (id: string) =>
    request<{ job_id: string; status: string }>(`/jobs/${encodeURIComponent(id)}/cancel`, {
      method: 'POST',
    }),
  getJobEventsUrl: (id: string) => `${getApiBase()}/jobs/${encodeURIComponent(id)}/events`,

  // Duplicate Review, Thumbnails & Dry-Run
  getFileThumbnailUrl: (fileId: number, size: 'thumb' | 'preview' = 'thumb') =>
    `${getApiBase()}/files/${fileId}/thumbnail?size=${size}`,
  listJobGroups: (
    jobId: string,
    params: {
      page?: number;
      limit?: number;
      status?: 'pending' | 'resolved' | 'ignored' | 'all';
      sort?: 'size_desc' | 'size_asc' | 'count_desc';
    } = {},
  ) => {
    const query = new URLSearchParams();
    if (params.page) query.set('page', String(params.page));
    if (params.limit) query.set('limit', String(params.limit));
    if (params.status) query.set('status', params.status);
    if (params.sort) query.set('sort', params.sort);
    const qs = query.toString();
    return request<PaginatedDuplicateGroups>(
      `/jobs/${encodeURIComponent(jobId)}/groups${qs ? `?${qs}` : ''}`,
    );
  },
  dryRunJob: (jobId: string) =>
    request<DryRunResponse>(`/jobs/${encodeURIComponent(jobId)}/dry-run`, {
      method: 'POST',
    }),
  applyAutoKeep: (jobId: string) =>
    request<ApplyAutoKeepResponse>(`/jobs/${encodeURIComponent(jobId)}/apply-auto-keep`, {
      method: 'POST',
    }),
  resolveGroup: (groupId: number, quarantineFileIds?: number[]) =>
    request<ResolveGroupResponse>(`/groups/${groupId}/resolve`, {
      method: 'POST',
      body: JSON.stringify(
        quarantineFileIds ? { quarantine_file_ids: quarantineFileIds } : {},
      ),
    }),
  ignoreGroup: (groupId: number) =>
    request<IgnoreGroupResponse>(`/groups/${groupId}/ignore`, {
      method: 'POST',
    }),

  // Quarantine & 1-Click Restore
  listQuarantineBatches: () =>
    request<{ batches: QuarantineBatchSummary[] }>('/quarantine/batches').then((r) => r.batches),
  getQuarantineBatchDetail: (
    batchId: string,
    params: { page?: number; limit?: number; status?: 'quarantined' | 'restored' | 'purged' | 'all' } = {},
  ) => {
    const query = new URLSearchParams();
    if (params.page) query.set('page', String(params.page));
    if (params.limit) query.set('limit', String(params.limit));
    if (params.status) query.set('status', params.status);
    const qs = query.toString();
    return request<QuarantineBatchDetail>(
      `/quarantine/batches/${encodeURIComponent(batchId)}${qs ? `?${qs}` : ''}`,
    );
  },
  restoreBatch: (batchId: string) =>
    request<RestoreBatchResponse>(`/quarantine/batches/${encodeURIComponent(batchId)}/restore`, {
      method: 'POST',
    }),
  restoreItem: (logId: number) =>
    request<QuarantineLogItem>(`/quarantine/items/${logId}/restore`, {
      method: 'POST',
    }),

  // Activity Logs
  listLogs: (
    params: {
      page?: number;
      limit?: number;
      level?: string;
      job_id?: string;
      category?: string;
    } = {},
  ) => {
    const query = new URLSearchParams();
    if (params.page) query.set('page', String(params.page));
    if (params.limit) query.set('limit', String(params.limit));
    if (params.level) query.set('level', params.level);
    if (params.job_id) query.set('job_id', params.job_id);
    if (params.category) query.set('category', params.category);
    const qs = query.toString();
    return request<PaginatedActivityLogs>(`/logs${qs ? `?${qs}` : ''}`);
  },
  clearLogs: (jobId?: string) => {
    const qs = jobId ? `?job_id=${encodeURIComponent(jobId)}` : '';
    return request<ClearLogsResponse>(`/logs${qs}`, {
      method: 'DELETE',
    });
  },
};

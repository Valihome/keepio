export type ThrottleProfile = 'silent' | 'balanced' | 'turbo';
export type ScanMode = 'exact' | 'media';
export type ScheduleCron = 'daily' | 'weekly' | 'monthly';
export type JobStatus =
  | 'idle'
  | 'running'
  | 'paused'
  | 'stopping'
  | 'completed'
  | 'cancelled'
  | 'failed';
export type GroupStatus = 'pending' | 'resolved' | 'ignored';
export type QuarantineStatus = 'quarantined' | 'restored' | 'purged';

export interface HealthResponse {
  status: string;
  version: string;
  cpu_cores: number;
  runtime_mode: 'docker' | 'desktop' | string;
}

export interface AuthStatusResponse {
  auth_enabled: boolean;
  authenticated: boolean;
}

export interface BrowseEntry {
  name: string;
  path: string;
}

export interface BrowseResponse {
  current_path: string | null;
  parent_path: string | null;
  entries: BrowseEntry[];
}

export interface AppSettings {
  theme: string;
  language: 'ro' | 'en';
  throttle_profile: ThrottleProfile;
  log_retention_days: number;
}

export interface SettingsPatch {
  theme?: string;
  language?: 'ro' | 'en';
  throttle_profile?: ThrottleProfile;
  log_retention_days?: number;
}

export interface JobFolder {
  id: number;
  job_id: string;
  path: string;
  priority: number;
  is_read_only: boolean;
}

export interface JobFolderInput {
  path: string;
  priority?: number;
  is_read_only?: boolean;
}

export interface Job {
  id: string;
  name: string;
  throttle_profile: ThrottleProfile;
  scan_mode: ScanMode;
  quarantine_dir: string;
  status: JobStatus;
  last_run_at: number | null;
  created_at: number;
  include_extensions: string | null;
  exclude_extensions: string | null;
  min_file_size_bytes: number;
  schedule_cron: ScheduleCron | null;
  schedule_hour: number;
  last_scheduled_run_at: string | null;
  folders: JobFolder[];
}

export interface CreateJobInput {
  name: string;
  throttle_profile?: ThrottleProfile;
  scan_mode?: ScanMode;
  quarantine_dir: string;
  folders: JobFolderInput[];
  include_extensions?: string | null;
  exclude_extensions?: string | null;
  min_file_size_bytes?: number;
  schedule_cron?: ScheduleCron | null;
  schedule_hour?: number;
}

export interface UpdateJobInput {
  name?: string;
  throttle_profile?: ThrottleProfile;
  scan_mode?: ScanMode;
  quarantine_dir?: string;
  folders?: JobFolderInput[];
  include_extensions?: string | null;
  exclude_extensions?: string | null;
  min_file_size_bytes?: number;
  schedule_cron?: ScheduleCron | null;
  schedule_hour?: number;
}

export interface ScanEvent {
  job_id: string;
  status: JobStatus;
  stage: string;
  files_scanned: number;
  files_unchanged: number;
  files_processed: number;
  files_total: number;
  errors_skipped: number;
  groups_found: number;
  message: string | null;
  timestamp: number;
}

export interface DuplicateItemView {
  id: number;
  file_id: number;
  path: string;
  folder_id: number | null;
  folder_path: string | null;
  is_read_only: boolean;
  priority: number;
  size: number;
  mtime: number;
  full_hash: string | null;
  file_status: string;
  recommendation: 'KEEP' | 'QUARANTINE' | string;
  reason: string;
}

export interface DuplicateGroupView {
  id: number;
  job_id: string;
  match_type: string;
  hash_signature: string;
  file_size: number;
  item_count: number;
  reclaimable_bytes: number;
  status: GroupStatus;
  items: DuplicateItemView[];
}

export interface PaginatedDuplicateGroups {
  job_id: string;
  page: number;
  limit: number;
  total: number;
  total_pages: number;
  groups: DuplicateGroupView[];
}

export interface DryRunPlannedAction {
  group_id: number;
  file_id: number;
  original_path: string;
  planned_quarantine_path: string;
  file_size: number;
  reason: string;
}

export interface DryRunResponse {
  job_id: string;
  groups_affected: number;
  files_to_quarantine: number;
  files_to_keep: number;
  reclaimable_bytes: number;
  reclaimable_gb: number;
  actions: DryRunPlannedAction[];
}

export interface FileMoveError {
  file_id: number;
  path: string;
  error: string;
}

export interface QuarantineLogItem {
  id: number;
  batch_id: string;
  file_id: number | null;
  original_path: string;
  quarantine_path: string;
  restored_path: string | null;
  file_size: number;
  full_hash: string;
  reason: string;
  status: QuarantineStatus;
  moved_at: number;
  restored_at: number | null;
}

export interface ResolveGroupResponse {
  group_id: number;
  batch_id: string | null;
  files_moved: number;
  total_bytes: number;
  items: QuarantineLogItem[];
  errors: FileMoveError[];
}

export interface IgnoreGroupResponse {
  group_id: number;
  status: string;
  pairs_added: number;
}

export interface ApplyAutoKeepResponse {
  job_id: string;
  batch_id: string | null;
  groups_resolved: number;
  files_moved: number;
  total_bytes: number;
  items: QuarantineLogItem[];
  errors: FileMoveError[];
}

export interface QuarantineBatchSummary {
  id: string;
  job_id: string | null;
  files_count: number;
  total_bytes: number;
  quarantined_count: number;
  restored_count: number;
  purged_count: number;
  created_at: number;
  restored_at: number | null;
}

export interface QuarantineBatchDetail {
  batch: QuarantineBatchSummary;
  page: number;
  limit: number;
  total: number;
  total_pages: number;
  items: QuarantineLogItem[];
}

export interface RestoreItemError {
  log_id: number;
  quarantine_path: string;
  original_path: string;
  error: string;
}

export interface RestoreBatchResponse {
  batch_id: string;
  restored_count: number;
  items: QuarantineLogItem[];
  errors: RestoreItemError[];
}

export type ActivityLogLevel = 'info' | 'success' | 'warn' | 'error';
export type ActivityLogCategory = 'scan' | 'quarantine' | 'restore' | 'system' | 'scheduler';

export interface ActivityLog {
  id: number;
  job_id: string | null;
  level: ActivityLogLevel | string;
  category: ActivityLogCategory | string;
  message: string;
  details: string | null;
  created_at: number;
}

export interface PaginatedActivityLogs {
  page: number;
  limit: number;
  total: number;
  total_pages: number;
  warn_count: number;
  error_count: number;
  logs: ActivityLog[];
}

export interface ClearLogsResponse {
  deleted: number;
}

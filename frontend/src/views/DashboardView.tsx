import React, { useMemo, useState } from 'react';
import {
  Activity,
  ArchiveRestore,
  Clock,
  Folder,
  Layers,
  Pencil,
  Play,
  Plus,
  ScrollText,
  Shield,
  SlidersHorizontal,
  Trash2,
} from 'lucide-react';
import type {
  CreateJobInput,
  Job,
  QuarantineBatchSummary,
  ThrottleProfile,
} from '../api/types';
import { useI18n } from '../i18n/I18nProvider';
import { formatBytes, formatTimestamp } from '../utils/format';
import { JobModal } from '../components/JobModal';
import { StatusBadge } from '../components/StatusBadge';

interface DashboardViewProps {
  jobs: Job[];
  batches: QuarantineBatchSummary[];
  defaultProfile: ThrottleProfile;
  cpuCores: number;
  loading: boolean;
  onCreateJob: (input: CreateJobInput) => Promise<void>;
  onUpdateJob: (id: string, input: CreateJobInput) => Promise<void>;
  onDeleteJob: (id: string) => Promise<void>;
  onStartScan: (jobId: string) => Promise<void>;
  onOpenLive: (jobId: string) => void;
  onOpenReview: (jobId: string) => void;
  onOpenJobLog: (jobId: string) => void;
  onOpenHelp: (topicId?: string) => void;
}

export const DashboardView: React.FC<DashboardViewProps> = ({
  jobs,
  batches,
  defaultProfile,
  cpuCores,
  loading,
  onCreateJob,
  onUpdateJob,
  onDeleteJob,
  onStartScan,
  onOpenLive,
  onOpenReview,
  onOpenJobLog,
  onOpenHelp,
}) => {
  const { t, language } = useI18n();
  const [modalOpen, setModalOpen] = useState(false);
  const [editingJob, setEditingJob] = useState<Job | null>(null);
  const [submitting, setSubmitting] = useState(false);
  const [busyJobId, setBusyJobId] = useState<string | null>(null);

  const stats = useMemo(() => {
    const activeScans = jobs.filter((j) => j.status === 'running' || j.status === 'paused').length;
    const activeBatches = batches.filter((b) => b.quarantined_count > 0);
    const quarantinedBytes = activeBatches.reduce((sum, b) => sum + b.total_bytes, 0);
    return {
      totalJobs: jobs.length,
      activeScans,
      quarantineBatches: activeBatches.length,
      quarantinedBytes,
    };
  }, [jobs, batches]);

  const handleOpenCreate = () => {
    setEditingJob(null);
    setModalOpen(true);
  };

  const handleOpenEdit = (job: Job) => {
    setEditingJob(job);
    setModalOpen(true);
  };

  const handleModalSubmit = async (payload: CreateJobInput, editingJobId?: string) => {
    setSubmitting(true);
    try {
      if (editingJobId) {
        await onUpdateJob(editingJobId, payload);
      } else {
        await onCreateJob(payload);
      }
    } finally {
      setSubmitting(false);
    }
  };

  const handleStart = async (jobId: string) => {
    setBusyJobId(jobId);
    try {
      await onStartScan(jobId);
    } finally {
      setBusyJobId(null);
    }
  };

  const handleDelete = async (job: Job) => {
    if (!window.confirm(t('dashboard.deleteConfirm', { name: job.name }))) return;
    setBusyJobId(job.id);
    try {
      await onDeleteJob(job.id);
    } finally {
      setBusyJobId(null);
    }
  };

  return (
    <div className="space-y-6">
      {/* Header */}
      <div className="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
        <div>
          <h1 className="m-0 text-2xl font-semibold tracking-tight" style={{ color: 'var(--text-primary)' }}>
            {t('dashboard.title')}
          </h1>
          <p className="m-0 mt-1 text-sm" style={{ color: 'var(--text-secondary)' }}>
            {t('dashboard.subtitle')}
          </p>
        </div>
        <button
          type="button"
          onClick={handleOpenCreate}
          className="btn-primary inline-flex items-center justify-center gap-2 px-4 py-2.5 text-sm font-medium"
        >
          <Plus className="h-4 w-4" />
          {t('dashboard.newJob')}
        </button>
      </div>

      {/* Summary KPI cards */}
      <div className="grid gap-3.5 sm:grid-cols-2 lg:grid-cols-4">
        {[
          {
            label: t('dashboard.totalJobs'),
            value: String(stats.totalJobs),
            icon: <Folder className="h-4 w-4" />,
            accent: 'var(--accent-primary)',
          },
          {
            label: t('dashboard.activeScans'),
            value: String(stats.activeScans),
            icon: <Activity className="h-4 w-4" />,
            accent: stats.activeScans > 0 ? 'var(--status-success)' : 'var(--text-secondary)',
          },
          {
            label: t('dashboard.quarantineBatches'),
            value: String(stats.quarantineBatches),
            icon: <ArchiveRestore className="h-4 w-4" />,
            accent: 'var(--status-warning)',
          },
          {
            label: t('dashboard.protectedSpace'),
            value: formatBytes(stats.quarantinedBytes),
            icon: <Shield className="h-4 w-4" />,
            accent: 'var(--status-success)',
          },
        ].map((kpi) => (
          <div key={kpi.label} className="surface-card p-4">
            <div className="flex items-center justify-between">
              <span className="text-xs font-medium" style={{ color: 'var(--text-secondary)' }}>
                {kpi.label}
              </span>
              <span style={{ color: kpi.accent }}>{kpi.icon}</span>
            </div>
            <div className="mt-2 text-2xl font-semibold tracking-tight" style={{ color: 'var(--text-primary)' }}>
              {kpi.value}
            </div>
          </div>
        ))}
      </div>

      {/* Jobs list */}
      {loading && jobs.length === 0 ? (
        <div className="surface-card p-10 text-center text-sm" style={{ color: 'var(--text-secondary)' }}>
          {t('common.loading')}
        </div>
      ) : jobs.length === 0 ? (
        <div className="surface-card flex flex-col items-center justify-center px-6 py-14 text-center">
          <div
            className="mb-4 flex h-12 w-12 items-center justify-center rounded-2xl"
            style={{ backgroundColor: 'var(--accent-primary-soft)', color: 'var(--accent-primary)' }}
          >
            <Folder className="h-6 w-6" />
          </div>
          <h3 className="m-0 text-base font-semibold" style={{ color: 'var(--text-primary)' }}>
            {t('dashboard.emptyTitle')}
          </h3>
          <p className="m-0 mt-1.5 max-w-md text-sm" style={{ color: 'var(--text-secondary)' }}>
            {t('dashboard.emptyDesc')}
          </p>
          <button
            type="button"
            onClick={handleOpenCreate}
            className="btn-primary mt-5 inline-flex items-center gap-2 px-4 py-2 text-sm font-medium"
          >
            <Plus className="h-4 w-4" />
            {t('dashboard.newJob')}
          </button>
        </div>
      ) : (
        <div className="grid gap-4">
          {jobs.map((job) => {
            const readOnlyCount = job.folders.filter((f) => f.is_read_only).length;
            const isActive = job.status === 'running' || job.status === 'paused';
            const isBusy = busyJobId === job.id;

            return (
              <article key={job.id} className="surface-card p-5">
                <div className="flex flex-col gap-4 lg:flex-row lg:items-start lg:justify-between">
                  <div className="min-w-0 flex-1 space-y-2.5">
                    <div className="flex flex-wrap items-center gap-2.5">
                      <h2 className="m-0 text-base font-semibold" style={{ color: 'var(--text-primary)' }}>
                        {job.name}
                      </h2>
                      <StatusBadge status={job.status} pulse={job.status === 'running'} />
                      <span
                        className="rounded-full px-2.5 py-0.5 text-xs font-medium"
                        style={{
                          backgroundColor: 'var(--bg-subtle)',
                          color: 'var(--text-secondary)',
                        }}
                      >
                        {t(`profiles.${job.throttle_profile}`)}
                      </span>
                      {readOnlyCount > 0 && (
                        <span
                          className="inline-flex items-center gap-1 rounded-full px-2.5 py-0.5 text-xs font-medium"
                          style={{
                            backgroundColor: 'var(--status-success-soft)',
                            color: 'var(--status-success)',
                          }}
                        >
                          <Shield className="h-3 w-3" />
                          {t('dashboard.readOnlyCount', { count: readOnlyCount })}
                        </span>
                      )}
                      {job.schedule_cron && (
                        <span
                          className="inline-flex items-center gap-1 rounded-full px-2.5 py-0.5 text-xs font-medium tabular-nums"
                          style={{
                            backgroundColor: 'var(--accent-primary-soft)',
                            color: 'var(--accent-primary)',
                          }}
                        >
                          <Clock className="h-3 w-3" />
                          {t(`dashboard.schedule.${job.schedule_cron}`)} ·{' '}
                          {`${String(job.schedule_hour ?? 3).padStart(2, '0')}:00`}
                        </span>
                      )}
                      {(job.include_extensions ||
                        job.exclude_extensions ||
                        job.min_file_size_bytes > 0) && (
                        <span
                          className="inline-flex items-center gap-1 rounded-full px-2.5 py-0.5 text-xs font-medium"
                          style={{
                            backgroundColor: 'var(--bg-subtle)',
                            color: 'var(--text-secondary)',
                          }}
                          title={[
                            job.include_extensions ? `+ ${job.include_extensions}` : null,
                            job.exclude_extensions ? `- ${job.exclude_extensions}` : null,
                            job.min_file_size_bytes > 0
                              ? `>= ${formatBytes(job.min_file_size_bytes)}`
                              : null,
                          ]
                            .filter(Boolean)
                            .join(' | ')}
                        >
                          <SlidersHorizontal className="h-3 w-3" />
                          {[
                            job.include_extensions
                              ? t('dashboard.filters.extensionsCount', {
                                  count: job.include_extensions
                                    .split(',')
                                    .filter(Boolean).length,
                                })
                              : null,
                            job.min_file_size_bytes > 0
                              ? t('dashboard.filters.minSizePrefix', {
                                  size: formatBytes(job.min_file_size_bytes),
                                })
                              : null,
                          ]
                            .filter(Boolean)
                            .join(' · ') || t('dashboard.filters.customBadge')}
                        </span>
                      )}
                    </div>

                    <div className="flex flex-wrap gap-x-5 gap-y-1 text-xs" style={{ color: 'var(--text-secondary)' }}>
                      <span>{t('dashboard.foldersCount', { count: job.folders.length })}</span>
                      <span>
                        {t('dashboard.lastRun')}:{' '}
                        <strong style={{ color: 'var(--text-primary)', fontWeight: 500 }}>
                          {job.last_run_at
                            ? formatTimestamp(job.last_run_at, language)
                            : t('common.never')}
                        </strong>
                      </span>
                      <span className="truncate font-mono">
                        {t('dashboard.form.quarantineLabel')}: {job.quarantine_dir}
                      </span>
                    </div>

                    {/* Folder pills */}
                    <div className="flex flex-wrap gap-2 pt-1">
                      {job.folders.map((folder) => (
                        <div
                          key={folder.id}
                          className="inline-flex max-w-full items-center gap-1.5 rounded-lg border px-2.5 py-1 text-xs"
                          style={{
                            backgroundColor: 'var(--bg-canvas)',
                            borderColor: folder.is_read_only
                              ? 'var(--status-success)'
                              : 'var(--border-subtle)',
                            color: 'var(--text-primary)',
                          }}
                        >
                          {folder.is_read_only && (
                            <Shield className="h-3 w-3 shrink-0" style={{ color: 'var(--status-success)' }} />
                          )}
                          <span className="truncate font-mono text-[11px]">{folder.path}</span>
                          <span
                            className="shrink-0 rounded px-1.5 py-0.2 text-[10px] font-semibold"
                            style={{
                              backgroundColor: 'var(--bg-subtle)',
                              color: 'var(--text-secondary)',
                            }}
                          >
                            P{folder.priority}
                          </span>
                        </div>
                      ))}
                    </div>
                  </div>

                  {/* Action Buttons */}
                  <div className="flex flex-wrap items-center gap-2 lg:shrink-0">
                    {isActive ? (
                      <button
                        type="button"
                        onClick={() => onOpenLive(job.id)}
                        className="btn-primary inline-flex items-center gap-1.5 px-3.5 py-2 text-xs font-medium"
                      >
                        <Activity className="h-3.5 w-3.5" />
                        {t('dashboard.viewLive')}
                      </button>
                    ) : (
                      <button
                        type="button"
                        disabled={isBusy}
                        onClick={() => handleStart(job.id)}
                        className="btn-primary inline-flex items-center gap-1.5 px-3.5 py-2 text-xs font-medium"
                      >
                        <Play className="h-3.5 w-3.5" />
                        {t('dashboard.startScan')}
                      </button>
                    )}

                    <button
                      type="button"
                      onClick={() => onOpenReview(job.id)}
                      className="btn-secondary inline-flex items-center gap-1.5 px-3 py-2 text-xs font-medium"
                    >
                      <Layers className="h-3.5 w-3.5" />
                      {t('dashboard.reviewDuplicates')}
                    </button>

                    <button
                      type="button"
                      onClick={() => onOpenJobLog(job.id)}
                      className="btn-secondary inline-flex items-center gap-1.5 px-3 py-2 text-xs font-medium"
                    >
                      <ScrollText className="h-3.5 w-3.5" />
                      {t('dashboard.viewLog')}
                    </button>

                    <button
                      type="button"
                      disabled={isActive || isBusy}
                      onClick={() => handleOpenEdit(job)}
                      className="btn-ghost p-2 disabled:opacity-40"
                      title={t('common.edit')}
                      aria-label={t('common.edit')}
                    >
                      <Pencil className="h-4 w-4" />
                    </button>

                    <button
                      type="button"
                      disabled={isActive || isBusy}
                      onClick={() => handleDelete(job)}
                      className="btn-ghost p-2 disabled:opacity-40"
                      style={{ color: 'var(--status-danger)' }}
                      title={t('common.delete')}
                      aria-label={t('common.delete')}
                    >
                      <Trash2 className="h-4 w-4" />
                    </button>
                  </div>
                </div>
              </article>
            );
          })}
        </div>
      )}

      <JobModal
        open={modalOpen}
        editingJob={editingJob}
        defaultProfile={defaultProfile}
        cpuCores={cpuCores}
        submitting={submitting}
        onClose={() => setModalOpen(false)}
        onSubmit={handleModalSubmit}
        onOpenHelp={onOpenHelp}
      />
    </div>
  );
};

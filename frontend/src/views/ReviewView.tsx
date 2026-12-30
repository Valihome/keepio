import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  CheckCircle2,
  EyeOff,
  FlaskConical,
  FolderOpen,
  Keyboard,
  Shield,
  Sparkles,
  Trash2,
  X,
} from 'lucide-react';
import { api } from '../api/client';
import type {
  DryRunResponse,
  DuplicateGroupView,
  DuplicateItemView,
  Job,
  PaginatedDuplicateGroups,
} from '../api/types';
import { useI18n } from '../i18n/I18nProvider';
import { formatBytes, formatTimestamp, getDirName, getFileName } from '../utils/format';
import { isTauriRuntime, revealInExplorer } from '../utils/tauri';
import { FileThumbnail } from '../components/FileThumbnail';
import { HelpTooltip } from '../components/HelpTooltip';
import { ImageLightboxModal } from '../components/ImageLightboxModal';
import { StatusBadge } from '../components/StatusBadge';

interface ReviewViewProps {
  jobs: Job[];
  selectedJobId: string | null;
  onSelectJob: (jobId: string) => void;
  onQuarantineUpdated: () => Promise<void>;
  onOpenHelp: (topicId?: string) => void;
  onNotify: (message: string, tone?: 'success' | 'error' | 'info') => void;
}

export const ReviewView: React.FC<ReviewViewProps> = ({
  jobs,
  selectedJobId,
  onSelectJob,
  onQuarantineUpdated,
  onOpenHelp,
  onNotify,
}) => {
  const { t, language } = useI18n();
  const isDesktop = useMemo(() => isTauriRuntime(), []);
  const activeJob = useMemo(
    () => jobs.find((j) => j.id === selectedJobId) ?? jobs[0] ?? null,
    [jobs, selectedJobId],
  );

  const [statusFilter, setStatusFilter] = useState<'pending' | 'resolved' | 'ignored' | 'all'>(
    'pending',
  );
  const [sortBy, setSortBy] = useState<'size_desc' | 'size_asc' | 'count_desc'>('size_desc');
  const [page, setPage] = useState(1);
  const [data, setData] = useState<PaginatedDuplicateGroups | null>(null);
  const [loading, setLoading] = useState(false);
  const [selectedIndex, setSelectedIndex] = useState(0);
  const [busyGroupId, setBusyGroupId] = useState<number | null>(null);
  const [dryRunLoading, setDryRunLoading] = useState(false);
  const [dryRunResult, setDryRunResult] = useState<DryRunResponse | null>(null);
  const [lightboxItem, setLightboxItem] = useState<DuplicateItemView | null>(null);
  const [applyingBulk, setApplyingBulk] = useState(false);

  const cardRefs = useRef<Map<number, HTMLElement>>(new Map());

  const fetchGroups = useCallback(async () => {
    if (!activeJob) {
      setData(null);
      return;
    }
    setLoading(true);
    try {
      const res = await api.listJobGroups(activeJob.id, {
        page,
        limit: 15,
        status: statusFilter,
        sort: sortBy,
      });
      setData(res);
      setSelectedIndex((prev) =>
        res.groups.length === 0 ? 0 : Math.min(prev, res.groups.length - 1),
      );
    } catch (err) {
      onNotify(err instanceof Error ? err.message : String(err), 'error');
    } finally {
      setLoading(false);
    }
  }, [activeJob, page, statusFilter, sortBy, onNotify]);

  useEffect(() => {
    void fetchGroups();
  }, [fetchGroups]);

  useEffect(() => {
    setPage(1);
    setSelectedIndex(0);
  }, [activeJob?.id, statusFilter, sortBy]);

  const groups = data?.groups ?? [];

  const handleResolveGroup = useCallback(
    async (group: DuplicateGroupView) => {
      if (group.status !== 'pending' || busyGroupId !== null) return;
      const hasTargets = group.items.some(
        (i) => i.recommendation === 'QUARANTINE' && !i.is_read_only && i.file_status === 'ok',
      );
      if (!hasTargets) {
        onNotify(t('review.noQuarantineTargets'), 'info');
        return;
      }
      setBusyGroupId(group.id);
      try {
        const res = await api.resolveGroup(group.id);
        if (res.files_moved > 0) {
          onNotify(
            t('review.toastResolved', {
              id: group.id,
              count: res.files_moved,
              size: formatBytes(res.total_bytes),
            }),
            'success',
          );
          await onQuarantineUpdated();
        } else {
          onNotify(t('review.toastNothingToMove'), 'info');
        }
        await fetchGroups();
      } catch (err) {
        onNotify(err instanceof Error ? err.message : String(err), 'error');
      } finally {
        setBusyGroupId(null);
      }
    },
    [busyGroupId, fetchGroups, onNotify, onQuarantineUpdated, t],
  );

  const handleIgnoreGroup = useCallback(
    async (group: DuplicateGroupView) => {
      if (group.status !== 'pending' || busyGroupId !== null) return;
      setBusyGroupId(group.id);
      try {
        const res = await api.ignoreGroup(group.id);
        onNotify(
          t('review.toastIgnored', { id: group.id, pairs: res.pairs_added }),
          'info',
        );
        await fetchGroups();
      } catch (err) {
        onNotify(err instanceof Error ? err.message : String(err), 'error');
      } finally {
        setBusyGroupId(null);
      }
    },
    [busyGroupId, fetchGroups, onNotify, t],
  );

  const handleRevealInExplorer = useCallback(
    async (filePath: string) => {
      try {
        await revealInExplorer(filePath);
      } catch (err) {
        onNotify(err instanceof Error ? err.message : String(err), 'error');
      }
    },
    [onNotify],
  );

  const handleDryRun = async () => {
    if (!activeJob) return;
    setDryRunLoading(true);
    try {
      const res = await api.dryRunJob(activeJob.id);
      setDryRunResult(res);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : String(err), 'error');
    } finally {
      setDryRunLoading(false);
    }
  };

  const handleApplyAutoKeep = async (skipConfirm = false) => {
    if (!activeJob) return;
    if (!skipConfirm && !window.confirm(t('review.applyConfirm'))) return;
    setApplyingBulk(true);
    try {
      const res = await api.applyAutoKeep(activeJob.id);
      setDryRunResult(null);
      if (res.files_moved > 0) {
        onNotify(
          t('review.toastApplied', {
            groups: res.groups_resolved,
            files: res.files_moved,
            size: formatBytes(res.total_bytes),
          }),
          'success',
        );
        await onQuarantineUpdated();
      } else {
        onNotify(t('review.toastNothingToMove'), 'info');
      }
      await fetchGroups();
    } catch (err) {
      onNotify(err instanceof Error ? err.message : String(err), 'error');
    } finally {
      setApplyingBulk(false);
    }
  };

  // Keyboard-First Review: ↑/↓ navigate groups, I Ignore, Enter Resolve
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (lightboxItem) {
        return;
      }

      if (dryRunResult) {
        if (event.key === 'Escape') setDryRunResult(null);
        return;
      }

      const target = event.target as HTMLElement | null;
      if (
        target &&
        (target.tagName === 'INPUT' ||
          target.tagName === 'TEXTAREA' ||
          target.tagName === 'SELECT' ||
          target.isContentEditable)
      ) {
        return;
      }

      if (groups.length === 0) return;

      if (event.key === 'ArrowDown') {
        event.preventDefault();
        setSelectedIndex((prev) => {
          const next = Math.min(groups.length - 1, prev + 1);
          const group = groups[next];
          if (group) {
            cardRefs.current.get(group.id)?.scrollIntoView({ behavior: 'smooth', block: 'nearest' });
          }
          return next;
        });
      } else if (event.key === 'ArrowUp') {
        event.preventDefault();
        setSelectedIndex((prev) => {
          const next = Math.max(0, prev - 1);
          const group = groups[next];
          if (group) {
            cardRefs.current.get(group.id)?.scrollIntoView({ behavior: 'smooth', block: 'nearest' });
          }
          return next;
        });
      } else if (event.key === 'i' || event.key === 'I') {
        const focused = groups[selectedIndex];
        if (focused && focused.status === 'pending') {
          event.preventDefault();
          void handleIgnoreGroup(focused);
        }
      } else if (event.key === 'Enter' && !event.metaKey && !event.ctrlKey && !event.altKey) {
        if (target?.tagName === 'BUTTON') return;
        const focused = groups[selectedIndex];
        if (focused && focused.status === 'pending') {
          event.preventDefault();
          void handleResolveGroup(focused);
        }
      }
    };

    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [dryRunResult, lightboxItem, groups, selectedIndex, handleIgnoreGroup, handleResolveGroup]);

  if (!activeJob) {
    return (
      <div className="space-y-4">
        <h1 className="m-0 text-2xl font-semibold tracking-tight" style={{ color: 'var(--text-primary)' }}>
          {t('review.title')}
        </h1>
        <div className="surface-card p-10 text-center text-sm" style={{ color: 'var(--text-secondary)' }}>
          {t('review.noJobs')}
        </div>
      </div>
    );
  }

  return (
    <div className="space-y-5">
      {/* Header */}
      <div className="flex flex-col gap-4 lg:flex-row lg:items-center lg:justify-between">
        <div>
          <h1 className="m-0 text-2xl font-semibold tracking-tight" style={{ color: 'var(--text-primary)' }}>
            {t('review.title')}
          </h1>
          <p className="m-0 mt-1 text-sm" style={{ color: 'var(--text-secondary)' }}>
            {t('review.subtitle')}
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-2.5">
          <div className="inline-flex items-center gap-1">
            <button
              type="button"
              disabled={dryRunLoading || applyingBulk}
              onClick={handleDryRun}
              className="btn-secondary inline-flex items-center gap-1.5 px-3.5 py-2 text-sm font-medium"
            >
              <FlaskConical className="h-4 w-4" style={{ color: 'var(--accent-primary)' }} />
              {dryRunLoading ? t('review.runningDryRun') : t('review.dryRunBtn')}
            </button>
            <HelpTooltip
              text={t('tooltips.dryRun')}
              helpTopicId="dry-run"
              onOpenHelp={onOpenHelp}
            />
          </div>

          <div className="inline-flex items-center gap-1">
            <button
              type="button"
              disabled={applyingBulk || dryRunLoading}
              onClick={() => handleApplyAutoKeep(false)}
              className="btn-primary inline-flex items-center gap-1.5 px-4 py-2 text-sm font-medium"
            >
              <Sparkles className="h-4 w-4" />
              {applyingBulk ? t('review.applyingAutoKeep') : t('review.applyAutoKeepBtn')}
            </button>
            <HelpTooltip
              text={t('tooltips.applyAutoKeep')}
              helpTopicId="apply-auto-keep"
              onOpenHelp={onOpenHelp}
            />
          </div>
        </div>
      </div>

      {/* Filter & Keyboard Bar */}
      <div className="surface-card flex flex-col gap-3 p-4 lg:flex-row lg:items-center lg:justify-between">
        <div className="flex flex-wrap items-center gap-2.5">
          <select
            value={activeJob.id}
            onChange={(e) => onSelectJob(e.target.value)}
            aria-label={t('common.selectJob')}
            className="input-field px-3 py-1.5 text-xs font-medium"
          >
            {jobs.map((j) => (
              <option key={j.id} value={j.id}>
                {j.name}
              </option>
            ))}
          </select>

          <div
            className="inline-flex rounded-xl p-1"
            style={{ backgroundColor: 'var(--bg-subtle)' }}
          >
            {(['pending', 'resolved', 'ignored', 'all'] as const).map((st) => {
              const active = statusFilter === st;
              return (
                <button
                  key={st}
                  type="button"
                  onClick={() => setStatusFilter(st)}
                  className="rounded-lg px-2.5 py-1 text-xs font-medium transition-all"
                  style={{
                    backgroundColor: active ? 'var(--bg-surface)' : 'transparent',
                    color: active ? 'var(--text-primary)' : 'var(--text-secondary)',
                    boxShadow: active ? 'var(--shadow-xs)' : 'none',
                  }}
                >
                  {st === 'all' ? t('common.all') : t(`status.${st}`)}
                </button>
              );
            })}
          </div>

          <select
            value={sortBy}
            onChange={(e) =>
              setSortBy(e.target.value as 'size_desc' | 'size_asc' | 'count_desc')
            }
            aria-label={t('review.sortBy')}
            className="input-field px-3 py-1.5 text-xs"
          >
            <option value="size_desc">{t('review.sortSizeDesc')}</option>
            <option value="size_asc">{t('review.sortSizeAsc')}</option>
            <option value="count_desc">{t('review.sortCountDesc')}</option>
          </select>
        </div>

        {/* Discrete Keyboard Shortcuts Hint */}
        <div
          className="flex flex-wrap items-center gap-3 text-xs"
          style={{ color: 'var(--text-secondary)' }}
        >
          <span className="inline-flex items-center gap-1 font-medium" style={{ color: 'var(--text-tertiary)' }}>
            <Keyboard className="h-3.5 w-3.5" />
          </span>
          <span className="inline-flex items-center gap-1">
            <kbd className="kbd-key">↑</kbd>
            <kbd className="kbd-key">↓</kbd>
            <span>{t('review.keyNav')}</span>
          </span>
          <span className="inline-flex items-center gap-1">
            <kbd className="kbd-key">Enter</kbd>
            <span>{t('review.keyResolve')}</span>
          </span>
          <span className="inline-flex items-center gap-1">
            <kbd className="kbd-key">I</kbd>
            <span>{t('review.keyIgnore')}</span>
          </span>
        </div>
      </div>

      {/* Groups list */}
      {loading && !data ? (
        <div className="surface-card p-10 text-center text-sm" style={{ color: 'var(--text-secondary)' }}>
          {t('common.loading')}
        </div>
      ) : groups.length === 0 ? (
        <div className="surface-card px-6 py-14 text-center">
          <h3 className="m-0 text-base font-semibold" style={{ color: 'var(--text-primary)' }}>
            {t('review.emptyTitle')}
          </h3>
          <p className="m-0 mt-1.5 text-sm" style={{ color: 'var(--text-secondary)' }}>
            {t('review.emptyDesc')}
          </p>
        </div>
      ) : (
        <div className="space-y-3.5">
          {groups.map((group, idx) => {
            const focused = idx === selectedIndex;
            const isBusy = busyGroupId === group.id;
            const canResolve =
              group.status === 'pending' &&
              group.items.some(
                (i) => i.recommendation === 'QUARANTINE' && !i.is_read_only && i.file_status === 'ok',
              );

            return (
              <section
                key={group.id}
                ref={(el) => {
                  if (el) cardRefs.current.set(group.id, el);
                  else cardRefs.current.delete(group.id);
                }}
                onClick={() => setSelectedIndex(idx)}
                className="surface-card overflow-hidden transition-all"
                style={{
                  borderColor: focused ? 'var(--accent-primary)' : 'var(--border-subtle)',
                  boxShadow: focused ? '0 0 0 2px var(--accent-primary-soft)' : 'var(--shadow-sm)',
                }}
              >
                {/* Group Header */}
                <div
                  className="flex flex-col gap-3 px-5 py-3.5 sm:flex-row sm:items-center sm:justify-between"
                  style={{
                    backgroundColor: focused ? 'var(--bg-active)' : 'var(--bg-canvas)',
                    borderBottom: '1px solid var(--border-subtle)',
                  }}
                >
                  <div className="flex flex-wrap items-center gap-2.5">
                    <span className="text-sm font-semibold" style={{ color: 'var(--text-primary)' }}>
                      {t('review.groupHeader', { id: group.id })}
                    </span>
                    <StatusBadge status={group.status} />
                    <span className="text-xs" style={{ color: 'var(--text-secondary)' }}>
                      {t('review.copies', { count: group.item_count })}
                    </span>
                    <span className="text-xs" style={{ color: 'var(--text-secondary)' }}>
                      · {t('review.fileSize')}:{' '}
                      <strong style={{ color: 'var(--text-primary)' }}>
                        {formatBytes(group.file_size)}
                      </strong>
                    </span>
                    <span className="text-xs font-medium" style={{ color: 'var(--status-success)' }}>
                      · {t('review.reclaimable')}: {formatBytes(group.reclaimable_bytes)}
                    </span>
                  </div>

                  {group.status === 'pending' && (
                    <div className="flex flex-wrap items-center gap-2">
                      <div className="inline-flex items-center gap-1">
                        <button
                          type="button"
                          disabled={isBusy}
                          onClick={(e) => {
                            e.stopPropagation();
                            void handleIgnoreGroup(group);
                          }}
                          className="btn-secondary inline-flex items-center gap-1.5 px-3 py-1.5 text-xs font-medium"
                        >
                          <EyeOff className="h-3.5 w-3.5" />
                          {t('review.ignoreBtn')}
                        </button>
                        <HelpTooltip
                          text={t('tooltips.ignorePair')}
                          helpTopicId="ignore-pair"
                          onOpenHelp={onOpenHelp}
                        />
                      </div>

                      <button
                        type="button"
                        disabled={isBusy || !canResolve}
                        onClick={(e) => {
                          e.stopPropagation();
                          void handleResolveGroup(group);
                        }}
                        className="btn-primary inline-flex items-center gap-1.5 px-3.5 py-1.5 text-xs font-medium"
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                        {t('review.resolveBtn')}
                      </button>
                    </div>
                  )}
                </div>

                {/* Files inside group */}
                <div className="divide-y" style={{ borderColor: 'var(--border-subtle)' }}>
                  {group.items.map((item) => (
                    <div
                      key={item.id}
                      className="flex flex-col gap-3 px-5 py-3 sm:flex-row sm:items-center sm:justify-between"
                    >
                      <div className="flex min-w-0 flex-1 items-center gap-3.5">
                        <FileThumbnail
                          fileId={item.file_id}
                          filePath={item.path}
                          onPreview={() => setLightboxItem(item)}
                        />
                        <div className="min-w-0 flex-1">
                          <div className="flex flex-wrap items-center gap-2">
                            <StatusBadge status={item.recommendation} />
                            <span
                              className="truncate text-sm font-medium"
                              style={{ color: 'var(--text-primary)' }}
                            >
                              {getFileName(item.path)}
                            </span>
                            {item.is_read_only && (
                              <span
                                className="inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-[11px] font-medium"
                                style={{
                                  backgroundColor: 'var(--status-success-soft)',
                                  color: 'var(--status-success)',
                                }}
                              >
                                <Shield className="h-3 w-3" />
                                {t('review.readOnlyBadge')}
                              </span>
                            )}
                            <span
                              className="rounded px-1.5 py-0.5 text-[11px]"
                              style={{
                                backgroundColor: 'var(--bg-subtle)',
                                color: 'var(--text-secondary)',
                              }}
                            >
                              {t('review.priorityBadge', { priority: item.priority })}
                            </span>
                          </div>
                          <div
                            className="mt-1 truncate font-mono text-xs"
                            style={{ color: 'var(--text-secondary)' }}
                            title={item.path}
                          >
                            {getDirName(item.path) || item.path}
                          </div>
                        </div>
                      </div>

                      <div className="flex shrink-0 items-center justify-between gap-3 sm:justify-end">
                        <div
                          className="flex flex-col items-start gap-0.5 text-xs sm:items-end"
                          style={{ color: 'var(--text-secondary)' }}
                        >
                          <span>{item.reason}</span>
                          <span style={{ color: 'var(--text-tertiary)' }}>
                            {t('review.modified')}: {formatTimestamp(item.mtime, language)}
                          </span>
                        </div>
                        {isDesktop && (
                          <button
                            type="button"
                            onClick={(e) => {
                              e.stopPropagation();
                              void handleRevealInExplorer(item.path);
                            }}
                            title={t('review.revealInExplorer')}
                            aria-label={t('review.revealInExplorer')}
                            className="btn-ghost inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-lg"
                          >
                            <FolderOpen className="h-4 w-4" />
                          </button>
                        )}
                      </div>
                    </div>
                  ))}
                </div>
              </section>
            );
          })}
        </div>
      )}

      {/* Pagination */}
      {data && data.total_pages > 1 && (
        <div className="flex items-center justify-between pt-2">
          <span className="text-xs" style={{ color: 'var(--text-secondary)' }}>
            {t('common.page', { page: data.page, total: data.total_pages })} ·{' '}
            {t('common.groups', { count: data.total })}
          </span>
          <div className="flex items-center gap-2">
            <button
              type="button"
              disabled={page <= 1}
              onClick={() => setPage((p) => Math.max(1, p - 1))}
              className="btn-secondary px-3 py-1.5 text-xs font-medium"
            >
              {t('common.previous')}
            </button>
            <button
              type="button"
              disabled={page >= data.total_pages}
              onClick={() => setPage((p) => Math.min(data.total_pages, p + 1))}
              className="btn-secondary px-3 py-1.5 text-xs font-medium"
            >
              {t('common.next')}
            </button>
          </div>
        </div>
      )}

      {/* Dry-Run Summary Modal */}
      {dryRunResult && (
        <div
          className="fixed inset-0 z-50 flex items-center justify-center p-4"
          style={{ backgroundColor: 'var(--bg-overlay)', backdropFilter: 'blur(6px)' }}
          onClick={() => setDryRunResult(null)}
        >
          <div
            className="surface-elevated flex max-h-[88vh] w-full max-w-3xl flex-col overflow-hidden"
            onClick={(e) => e.stopPropagation()}
          >
            <div
              className="flex items-center justify-between px-6 py-4"
              style={{ borderBottom: '1px solid var(--border-subtle)' }}
            >
              <div>
                <h3 className="m-0 text-lg font-semibold" style={{ color: 'var(--text-primary)' }}>
                  {t('review.dryRunModal.title')}
                </h3>
                <p className="m-0 mt-0.5 text-xs" style={{ color: 'var(--text-secondary)' }}>
                  {t('review.dryRunModal.subtitle')}
                </p>
              </div>
              <button
                type="button"
                onClick={() => setDryRunResult(null)}
                className="btn-ghost p-1.5"
                aria-label={t('common.close')}
              >
                <X className="h-4 w-4" />
              </button>
            </div>

            <div className="flex-1 space-y-4 overflow-y-auto px-6 py-5">
              {/* Metrics Grid */}
              <div className="grid gap-3 sm:grid-cols-4">
                {[
                  {
                    label: t('review.dryRunModal.groupsAffected'),
                    value: String(dryRunResult.groups_affected),
                  },
                  {
                    label: t('review.dryRunModal.filesToQuarantine'),
                    value: String(dryRunResult.files_to_quarantine),
                  },
                  {
                    label: t('review.dryRunModal.filesToKeep'),
                    value: String(dryRunResult.files_to_keep),
                  },
                  {
                    label: t('review.dryRunModal.reclaimableSpace'),
                    value: `${dryRunResult.reclaimable_gb.toFixed(2)} GB (${formatBytes(dryRunResult.reclaimable_bytes)})`,
                  },
                ].map((metric) => (
                  <div
                    key={metric.label}
                    className="rounded-xl border p-3"
                    style={{
                      backgroundColor: 'var(--bg-canvas)',
                      borderColor: 'var(--border-subtle)',
                    }}
                  >
                    <div className="text-[11px]" style={{ color: 'var(--text-secondary)' }}>
                      {metric.label}
                    </div>
                    <div
                      className="mt-1 text-base font-semibold"
                      style={{ color: 'var(--text-primary)' }}
                    >
                      {metric.value}
                    </div>
                  </div>
                ))}
              </div>

              {/* Read-Only 0 Files Guarantee */}
              <div
                className="flex items-start gap-3 rounded-xl border p-4"
                style={{
                  backgroundColor: 'var(--status-success-soft)',
                  borderColor: 'var(--status-success)',
                  color: 'var(--status-success)',
                }}
              >
                <CheckCircle2 className="mt-0.5 h-5 w-5 shrink-0" />
                <div>
                  <div className="text-sm font-semibold">
                    {t('review.dryRunModal.readOnlyGuaranteeTitle')}
                  </div>
                  <p className="m-0 mt-0.5 text-xs opacity-90">
                    {t('review.dryRunModal.readOnlyGuaranteeDesc')}
                  </p>
                </div>
              </div>

              {/* Planned Actions Preview */}
              <div>
                <h4 className="m-0 mb-2 text-xs font-semibold uppercase tracking-wide" style={{ color: 'var(--text-tertiary)' }}>
                  {t('review.dryRunModal.previewActions', {
                    count: dryRunResult.actions.length,
                  })}
                </h4>
                {dryRunResult.actions.length === 0 ? (
                  <p className="m-0 text-sm" style={{ color: 'var(--text-secondary)' }}>
                    {t('review.dryRunModal.emptyActions')}
                  </p>
                ) : (
                  <div
                    className="max-h-64 divide-y overflow-y-auto rounded-xl border"
                    style={{
                      backgroundColor: 'var(--bg-canvas)',
                      borderColor: 'var(--border-subtle)',
                    }}
                  >
                    {dryRunResult.actions.map((act) => (
                      <div key={`${act.group_id}-${act.file_id}`} className="p-3 text-xs">
                        <div className="flex items-center justify-between gap-2">
                          <span className="truncate font-mono" style={{ color: 'var(--text-primary)' }}>
                            {act.original_path}
                          </span>
                          <span className="shrink-0 font-medium" style={{ color: 'var(--text-secondary)' }}>
                            {formatBytes(act.file_size)}
                          </span>
                        </div>
                        <div className="mt-1 truncate font-mono text-[11px]" style={{ color: 'var(--text-tertiary)' }}>
                          → {act.planned_quarantine_path}
                        </div>
                      </div>
                    ))}
                  </div>
                )}
              </div>
            </div>

            <div
              className="flex items-center justify-end gap-2.5 px-6 py-4"
              style={{ borderTop: '1px solid var(--border-subtle)' }}
            >
              <button
                type="button"
                onClick={() => setDryRunResult(null)}
                className="btn-secondary px-4 py-2 text-sm font-medium"
              >
                {t('common.close')}
              </button>
              {dryRunResult.files_to_quarantine > 0 && (
                <button
                  type="button"
                  disabled={applyingBulk}
                  onClick={() => handleApplyAutoKeep(true)}
                  className="btn-primary inline-flex items-center gap-1.5 px-4 py-2 text-sm font-medium"
                >
                  <Sparkles className="h-4 w-4" />
                  {t('review.dryRunModal.proceedApply')}
                </button>
              )}
            </div>
          </div>
        </div>
      )}
      {/* Image Lightbox Modal */}
      <ImageLightboxModal item={lightboxItem} onClose={() => setLightboxItem(null)} />
    </div>
  );
};

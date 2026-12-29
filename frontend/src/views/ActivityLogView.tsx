import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  AlertCircle,
  AlertTriangle,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  Info,
  RefreshCw,
  ScrollText,
  Trash2,
} from 'lucide-react';
import { api } from '../api/client';
import type { ActivityLog, Job, PaginatedActivityLogs } from '../api/types';
import { useI18n } from '../i18n/I18nProvider';
import { formatTimestamp } from '../utils/format';

interface ActivityLogViewProps {
  jobs: Job[];
  initialJobId: string | null;
  onLogsSummaryChanged: (warnCount: number, errorCount: number) => void;
  onNotify: (message: string, tone?: 'success' | 'error' | 'info') => void;
}

type LevelFilter = 'all' | 'issues';

function levelAppearance(level: string): {
  bg: string;
  fg: string;
  icon: React.ReactNode;
} {
  switch (level) {
    case 'success':
      return {
        bg: 'var(--status-success-soft)',
        fg: 'var(--status-success)',
        icon: <CheckCircle2 className="h-3.5 w-3.5" />,
      };
    case 'warn':
      return {
        bg: 'var(--status-warning-soft)',
        fg: 'var(--status-warning)',
        icon: <AlertTriangle className="h-3.5 w-3.5" />,
      };
    case 'error':
      return {
        bg: 'var(--status-danger-soft)',
        fg: 'var(--status-danger)',
        icon: <AlertCircle className="h-3.5 w-3.5" />,
      };
    default:
      return {
        bg: 'var(--status-info-soft)',
        fg: 'var(--status-info)',
        icon: <Info className="h-3.5 w-3.5" />,
      };
  }
}

export const ActivityLogView: React.FC<ActivityLogViewProps> = ({
  jobs,
  initialJobId,
  onLogsSummaryChanged,
  onNotify,
}) => {
  const { t, language } = useI18n();
  const [levelFilter, setLevelFilter] = useState<LevelFilter>('all');
  const [jobFilter, setJobFilter] = useState<string>(initialJobId ?? '');
  const [page, setPage] = useState(1);
  const [data, setData] = useState<PaginatedActivityLogs | null>(null);
  const [loading, setLoading] = useState(false);
  const [clearing, setClearing] = useState(false);
  const [expandedIds, setExpandedIds] = useState<Set<number>>(() => new Set());

  const onLogsSummaryChangedRef = useRef(onLogsSummaryChanged);
  const onNotifyRef = useRef(onNotify);
  const requestSeqRef = useRef(0);

  useEffect(() => {
    onLogsSummaryChangedRef.current = onLogsSummaryChanged;
  }, [onLogsSummaryChanged]);

  useEffect(() => {
    onNotifyRef.current = onNotify;
  }, [onNotify]);

  useEffect(() => {
    if (initialJobId !== null) {
      setJobFilter(initialJobId);
      setPage(1);
    }
  }, [initialJobId]);

  const jobNamesById = useMemo(() => {
    const map = new Map<string, string>();
    for (const j of jobs) {
      map.set(j.id, j.name);
    }
    return map;
  }, [jobs]);

  const fetchLogs = useCallback(
    async (options?: { silent?: boolean }) => {
      const seq = ++requestSeqRef.current;
      const silent = options?.silent ?? false;
      if (!silent) {
        setLoading(true);
      }
      try {
        const res = await api.listLogs({
          page,
          limit: 50,
          level: levelFilter === 'issues' ? 'warn,error' : undefined,
          job_id: jobFilter || undefined,
        });
        if (seq !== requestSeqRef.current) return;
        setData(res);
        onLogsSummaryChangedRef.current(res.warn_count, res.error_count);
      } catch (err) {
        if (seq !== requestSeqRef.current) return;
        if (!silent) {
          onNotifyRef.current(err instanceof Error ? err.message : String(err), 'error');
        }
      } finally {
        if (seq === requestSeqRef.current && !silent) {
          setLoading(false);
        }
      }
    },
    [page, levelFilter, jobFilter],
  );

  useEffect(() => {
    void fetchLogs();
  }, [fetchLogs]);

  const toggleExpand = (id: number) => {
    setExpandedIds((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const handleClear = async () => {
    if (!window.confirm(t('logs.clearConfirm'))) return;
    setClearing(true);
    try {
      const res = await api.clearLogs();
      onNotify(t('logs.clearedToast', { count: res.deleted }), 'info');
      setPage(1);
      setExpandedIds(new Set());
      await fetchLogs();
    } catch (err) {
      onNotify(err instanceof Error ? err.message : String(err), 'error');
    } finally {
      setClearing(false);
    }
  };

  const logs: ActivityLog[] = data?.logs ?? [];
  const totalIssues = (data?.warn_count ?? 0) + (data?.error_count ?? 0);

  return (
    <div className="space-y-5">
      {/* Header */}
      <div className="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
        <div>
          <h1
            className="m-0 text-2xl font-semibold tracking-tight"
            style={{ color: 'var(--text-primary)' }}
          >
            {t('logs.title')}
          </h1>
          <p className="m-0 mt-1 text-sm" style={{ color: 'var(--text-secondary)' }}>
            {t('logs.subtitle')}
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <button
            type="button"
            disabled={loading}
            onClick={() => void fetchLogs()}
            className="btn-secondary inline-flex items-center gap-1.5 px-3.5 py-2 text-xs font-medium"
          >
            <RefreshCw className={`h-3.5 w-3.5 ${loading ? 'animate-spin' : ''}`} />
            {t('common.refresh')}
          </button>

          <button
            type="button"
            disabled={clearing || (data?.total ?? 0) === 0}
            onClick={() => void handleClear()}
            className="btn-danger inline-flex items-center gap-1.5 px-3.5 py-2 text-xs font-medium disabled:opacity-40"
          >
            <Trash2 className="h-3.5 w-3.5" />
            {t('logs.clearBtn')}
          </button>
        </div>
      </div>

      {/* Filters bar */}
      <div className="surface-card flex flex-col gap-3 p-4 sm:flex-row sm:items-center sm:justify-between">
        <div
          className="inline-flex rounded-xl p-1"
          style={{ backgroundColor: 'var(--bg-subtle)' }}
        >
          <button
            type="button"
            onClick={() => {
              setLevelFilter('all');
              setPage(1);
            }}
            className="rounded-lg px-3 py-1.5 text-xs font-medium transition-all"
            style={{
              backgroundColor: levelFilter === 'all' ? 'var(--bg-surface)' : 'transparent',
              color: levelFilter === 'all' ? 'var(--text-primary)' : 'var(--text-secondary)',
              boxShadow: levelFilter === 'all' ? 'var(--shadow-xs)' : 'none',
            }}
          >
            {t('logs.filterAll')}
          </button>

          <button
            type="button"
            onClick={() => {
              setLevelFilter('issues');
              setPage(1);
            }}
            className="inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-medium transition-all"
            style={{
              backgroundColor: levelFilter === 'issues' ? 'var(--bg-surface)' : 'transparent',
              color: levelFilter === 'issues' ? 'var(--text-primary)' : 'var(--text-secondary)',
              boxShadow: levelFilter === 'issues' ? 'var(--shadow-xs)' : 'none',
            }}
          >
            <span>{t('logs.filterIssues')}</span>
            {totalIssues > 0 && (
              <span
                className="rounded-full px-1.5 py-0.2 text-[10px] font-semibold"
                style={{
                  backgroundColor:
                    (data?.error_count ?? 0) > 0
                      ? 'var(--status-danger-soft)'
                      : 'var(--status-warning-soft)',
                  color:
                    (data?.error_count ?? 0) > 0
                      ? 'var(--status-danger)'
                      : 'var(--status-warning)',
                }}
              >
                {totalIssues}
              </span>
            )}
          </button>
        </div>

        <div className="flex items-center gap-2">
          <select
            value={jobFilter}
            onChange={(e) => {
              setJobFilter(e.target.value);
              setPage(1);
            }}
            aria-label={t('common.selectJob')}
            className="input-field px-3 py-1.5 text-xs font-medium"
          >
            <option value="">{t('logs.allJobs')}</option>
            {jobs.map((j) => (
              <option key={j.id} value={j.id}>
                {j.name}
              </option>
            ))}
          </select>
        </div>
      </div>

      {/* Log entries */}
      {loading && !data ? (
        <div
          className="surface-card p-10 text-center text-sm"
          style={{ color: 'var(--text-secondary)' }}
        >
          {t('common.loading')}
        </div>
      ) : logs.length === 0 ? (
        <div className="surface-card flex flex-col items-center justify-center px-6 py-14 text-center">
          <div
            className="mb-4 flex h-12 w-12 items-center justify-center rounded-2xl"
            style={{ backgroundColor: 'var(--bg-subtle)', color: 'var(--text-secondary)' }}
          >
            <ScrollText className="h-6 w-6" />
          </div>
          <h3 className="m-0 text-base font-semibold" style={{ color: 'var(--text-primary)' }}>
            {t('logs.emptyTitle')}
          </h3>
          <p className="m-0 mt-1.5 max-w-md text-sm" style={{ color: 'var(--text-secondary)' }}>
            {t('logs.emptyDesc')}
          </p>
        </div>
      ) : (
        <div
          className="surface-card divide-y overflow-hidden"
          style={{ borderColor: 'var(--border-subtle)' }}
        >
          {logs.map((entry) => {
            const style = levelAppearance(entry.level);
            const hasDetails = Boolean(entry.details && entry.details.trim().length > 0);
            const expanded = expandedIds.has(entry.id);
            const jobName = entry.job_id ? jobNamesById.get(entry.job_id) : null;
            const levelLabel = t(`logs.levels.${entry.level}`);
            const categoryLabel = t(`logs.categories.${entry.category}`);

            return (
              <div key={entry.id} className="px-5 py-3.5 transition-colors">
                <div className="flex flex-col gap-2 sm:flex-row sm:items-start sm:justify-between">
                  <div className="min-w-0 flex-1 space-y-1">
                    <div className="flex flex-wrap items-center gap-2">
                      <span
                        className="inline-flex items-center gap-1 rounded-full px-2.5 py-0.5 text-[11px] font-semibold"
                        style={{ backgroundColor: style.bg, color: style.fg }}
                      >
                        {style.icon}
                        <span>{levelLabel}</span>
                      </span>

                      <span
                        className="rounded-md px-2 py-0.5 text-[11px] font-medium"
                        style={{
                          backgroundColor: 'var(--bg-subtle)',
                          color: 'var(--text-secondary)',
                        }}
                      >
                        {categoryLabel}
                      </span>

                      {jobName && (
                        <span
                          className="truncate rounded-md px-2 py-0.5 text-[11px] font-medium"
                          style={{
                            backgroundColor: 'var(--accent-primary-soft)',
                            color: 'var(--accent-primary)',
                          }}
                        >
                          {jobName}
                        </span>
                      )}

                      <span
                        className="text-[11px] tabular-nums"
                        style={{ color: 'var(--text-tertiary)' }}
                      >
                        {formatTimestamp(entry.created_at, language)}
                      </span>
                    </div>

                    <p
                      className="m-0 text-sm leading-snug font-medium"
                      style={{ color: 'var(--text-primary)' }}
                    >
                      {entry.message}
                    </p>
                  </div>

                  {hasDetails && (
                    <button
                      type="button"
                      onClick={() => toggleExpand(entry.id)}
                      className="btn-ghost inline-flex shrink-0 items-center gap-1 px-2.5 py-1 text-xs font-medium"
                    >
                      <span>{expanded ? t('logs.hideDetails') : t('logs.showDetails')}</span>
                      {expanded ? (
                        <ChevronUp className="h-3.5 w-3.5" />
                      ) : (
                        <ChevronDown className="h-3.5 w-3.5" />
                      )}
                    </button>
                  )}
                </div>

                {hasDetails && expanded && (
                  <pre
                    className="mt-2.5 mb-0 overflow-x-auto rounded-xl border p-3 font-mono text-xs leading-relaxed whitespace-pre-wrap break-all"
                    style={{
                      backgroundColor: 'var(--bg-canvas)',
                      borderColor: 'var(--border-subtle)',
                      color: 'var(--text-secondary)',
                    }}
                  >
                    {entry.details}
                  </pre>
                )}
              </div>
            );
          })}
        </div>
      )}

      {/* Pagination */}
      {data && data.total_pages > 1 && (
        <div className="flex items-center justify-between pt-1">
          <span className="text-xs" style={{ color: 'var(--text-secondary)' }}>
            {t('common.page', { page: data.page, total: data.total_pages })}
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
    </div>
  );
};

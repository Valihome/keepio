import React, { useCallback, useEffect, useState } from 'react';
import { ArchiveRestore, CheckCircle2, RefreshCw, RotateCcw, ShieldCheck } from 'lucide-react';
import { api } from '../api/client';
import type { QuarantineBatchDetail, QuarantineBatchSummary } from '../api/types';
import { useI18n } from '../i18n/I18nProvider';
import { formatBytes, formatTimestamp, getFileName, shortId } from '../utils/format';
import { HelpTooltip } from '../components/HelpTooltip';
import { StatusBadge } from '../components/StatusBadge';

interface QuarantineViewProps {
  batches: QuarantineBatchSummary[];
  onRefreshBatches: () => Promise<void>;
  onOpenHelp: (topicId?: string) => void;
  onNotify: (message: string, tone?: 'success' | 'error' | 'info') => void;
}

export const QuarantineView: React.FC<QuarantineViewProps> = ({
  batches,
  onRefreshBatches,
  onOpenHelp,
  onNotify,
}) => {
  const { t, language } = useI18n();
  const [selectedBatchId, setSelectedBatchId] = useState<string | null>(batches[0]?.id ?? null);
  const [detail, setDetail] = useState<QuarantineBatchDetail | null>(null);
  const [page, setPage] = useState(1);
  const [loadingDetail, setLoadingDetail] = useState(false);
  const [restoringBatch, setRestoringBatch] = useState(false);
  const [restoringItemId, setRestoringItemId] = useState<number | null>(null);

  useEffect(() => {
    if (!selectedBatchId && batches.length > 0) {
      setSelectedBatchId(batches[0].id);
    } else if (selectedBatchId && !batches.some((b) => b.id === selectedBatchId)) {
      setSelectedBatchId(batches[0]?.id ?? null);
    }
  }, [batches, selectedBatchId]);

  const loadDetail = useCallback(async () => {
    if (!selectedBatchId) {
      setDetail(null);
      return;
    }
    setLoadingDetail(true);
    try {
      const res = await api.getQuarantineBatchDetail(selectedBatchId, {
        page,
        limit: 25,
        status: 'all',
      });
      setDetail(res);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : String(err), 'error');
    } finally {
      setLoadingDetail(false);
    }
  }, [selectedBatchId, page, onNotify]);

  useEffect(() => {
    void loadDetail();
  }, [loadDetail]);

  const handleRestoreBatch = async (batchId: string) => {
    setRestoringBatch(true);
    try {
      const res = await api.restoreBatch(batchId);
      onNotify(t('quarantine.toastBatchRestored', { count: res.restored_count }), 'success');
      await onRefreshBatches();
      await loadDetail();
    } catch (err) {
      onNotify(err instanceof Error ? err.message : String(err), 'error');
    } finally {
      setRestoringBatch(false);
    }
  };

  const handleRestoreItem = async (logId: number) => {
    setRestoringItemId(logId);
    try {
      const updated = await api.restoreItem(logId);
      onNotify(
        t('quarantine.toastItemRestored', {
          path: updated.restored_path ?? updated.original_path,
        }),
        'success',
      );
      await onRefreshBatches();
      await loadDetail();
    } catch (err) {
      onNotify(err instanceof Error ? err.message : String(err), 'error');
    } finally {
      setRestoringItemId(null);
    }
  };

  return (
    <div className="space-y-6">
      {/* Header */}
      <div className="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
        <div>
          <div className="flex items-center gap-2">
            <h1 className="m-0 text-2xl font-semibold tracking-tight" style={{ color: 'var(--text-primary)' }}>
              {t('quarantine.title')}
            </h1>
            <HelpTooltip
              text={t('tooltips.zeroOverwrite')}
              helpTopicId="zero-overwrite"
              onOpenHelp={onOpenHelp}
            />
          </div>
          <p className="m-0 mt-1 text-sm" style={{ color: 'var(--text-secondary)' }}>
            {t('quarantine.subtitle')}
          </p>
        </div>

        <button
          type="button"
          onClick={() => {
            void onRefreshBatches();
            void loadDetail();
          }}
          className="btn-secondary inline-flex items-center gap-1.5 px-3.5 py-2 text-xs font-medium"
        >
          <RefreshCw className="h-3.5 w-3.5" />
          {t('common.refresh')}
        </button>
      </div>

      {batches.length === 0 ? (
        <div className="surface-card flex flex-col items-center justify-center px-6 py-14 text-center">
          <div
            className="mb-4 flex h-12 w-12 items-center justify-center rounded-2xl"
            style={{ backgroundColor: 'var(--status-success-soft)', color: 'var(--status-success)' }}
          >
            <ArchiveRestore className="h-6 w-6" />
          </div>
          <h3 className="m-0 text-base font-semibold" style={{ color: 'var(--text-primary)' }}>
            {t('quarantine.emptyTitle')}
          </h3>
          <p className="m-0 mt-1.5 max-w-md text-sm" style={{ color: 'var(--text-secondary)' }}>
            {t('quarantine.emptyDesc')}
          </p>
        </div>
      ) : (
        <div className="grid gap-5 lg:grid-cols-12">
          {/* Left column: Batches list */}
          <div className="space-y-2.5 lg:col-span-4">
            <h2
              className="m-0 px-1 text-xs font-semibold uppercase tracking-wide"
              style={{ color: 'var(--text-tertiary)' }}
            >
              {t('quarantine.batchesTitle')} ({batches.length})
            </h2>
            {batches.map((batch) => {
              const selected = batch.id === selectedBatchId;
              const fullyRestored = batch.quarantined_count === 0 && batch.restored_count > 0;
              return (
                <button
                  key={batch.id}
                  type="button"
                  onClick={() => {
                    setSelectedBatchId(batch.id);
                    setPage(1);
                  }}
                  className="surface-card block w-full p-4 text-left transition-all"
                  style={{
                    borderColor: selected ? 'var(--accent-primary)' : 'var(--border-subtle)',
                    backgroundColor: selected ? 'var(--bg-active)' : 'var(--bg-surface)',
                  }}
                >
                  <div className="flex items-center justify-between gap-2">
                    <span className="font-mono text-xs font-semibold" style={{ color: 'var(--text-primary)' }}>
                      {t('quarantine.batchId')} #{shortId(batch.id)}
                    </span>
                    <StatusBadge status={fullyRestored ? 'restored' : 'quarantined'} />
                  </div>
                  <div className="mt-2 flex items-center justify-between text-xs" style={{ color: 'var(--text-secondary)' }}>
                    <span>
                      {t('quarantine.filesSummary', {
                        quarantined: batch.quarantined_count,
                        restored: batch.restored_count,
                      })}
                    </span>
                    <strong style={{ color: 'var(--text-primary)' }}>
                      {formatBytes(batch.total_bytes)}
                    </strong>
                  </div>
                  <div className="mt-1.5 text-[11px]" style={{ color: 'var(--text-tertiary)' }}>
                    {t('quarantine.createdAt')}: {formatTimestamp(batch.created_at, language)}
                  </div>
                </button>
              );
            })}
          </div>

          {/* Right column: Selected Batch Details */}
          <div className="lg:col-span-8">
            {!detail ? (
              <div className="surface-card p-10 text-center text-sm" style={{ color: 'var(--text-secondary)' }}>
                {loadingDetail ? t('common.loading') : t('quarantine.selectBatchHint')}
              </div>
            ) : (
              <div className="surface-card overflow-hidden">
                <div
                  className="flex flex-col gap-3 px-5 py-4 sm:flex-row sm:items-center sm:justify-between"
                  style={{
                    backgroundColor: 'var(--bg-canvas)',
                    borderBottom: '1px solid var(--border-subtle)',
                  }}
                >
                  <div>
                    <div className="flex items-center gap-2">
                      <h3 className="m-0 text-base font-semibold" style={{ color: 'var(--text-primary)' }}>
                        {t('quarantine.batchDetails')} · #{shortId(detail.batch.id)}
                      </h3>
                      <span className="text-xs font-medium" style={{ color: 'var(--text-secondary)' }}>
                        ({formatBytes(detail.batch.total_bytes)})
                      </span>
                    </div>
                    <p className="m-0 mt-0.5 text-xs" style={{ color: 'var(--text-secondary)' }}>
                      {t('quarantine.createdAt')}: {formatTimestamp(detail.batch.created_at, language)}
                      {detail.batch.restored_at && (
                        <>
                          {' '}
                          · {t('quarantine.restoredAt')}:{' '}
                          {formatTimestamp(detail.batch.restored_at, language)}
                        </>
                      )}
                    </p>
                  </div>

                  {detail.batch.quarantined_count > 0 && (
                    <button
                      type="button"
                      disabled={restoringBatch}
                      onClick={() => handleRestoreBatch(detail.batch.id)}
                      className="btn-primary inline-flex items-center gap-1.5 px-4 py-2 text-xs font-medium"
                    >
                      <RotateCcw className="h-3.5 w-3.5" />
                      {restoringBatch
                        ? t('quarantine.restoring')
                        : t('quarantine.restoreBatchBtn')}
                    </button>
                  )}
                </div>

                {/* File items */}
                <div className="divide-y" style={{ borderColor: 'var(--border-subtle)' }}>
                  {detail.items.map((item) => {
                    const isRestored = item.status === 'restored';
                    const collisionRenamed =
                      isRestored &&
                      item.restored_path &&
                      item.restored_path !== item.original_path;

                    return (
                      <div
                        key={item.id}
                        className="flex flex-col gap-3 px-5 py-4 sm:flex-row sm:items-start sm:justify-between"
                      >
                        <div className="min-w-0 flex-1 space-y-1">
                          <div className="flex flex-wrap items-center gap-2">
                            <span className="text-sm font-medium" style={{ color: 'var(--text-primary)' }}>
                              {getFileName(item.original_path)}
                            </span>
                            <StatusBadge status={item.status} />
                            <span className="text-xs" style={{ color: 'var(--text-secondary)' }}>
                              {formatBytes(item.file_size)}
                            </span>
                            {collisionRenamed && (
                              <span
                                className="inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-[11px] font-medium"
                                style={{
                                  backgroundColor: 'var(--status-info-soft)',
                                  color: 'var(--status-info)',
                                }}
                              >
                                <ShieldCheck className="h-3 w-3" />
                                {t('quarantine.collisionRenamed')}
                              </span>
                            )}
                          </div>

                          <div className="space-y-0.5 text-[11px]" style={{ color: 'var(--text-secondary)' }}>
                            <div className="truncate font-mono" title={item.original_path}>
                              <strong style={{ color: 'var(--text-tertiary)' }}>
                                {t('quarantine.originalPath')}:
                              </strong>{' '}
                              {item.original_path}
                            </div>
                            <div className="truncate font-mono" title={item.quarantine_path}>
                              <strong style={{ color: 'var(--text-tertiary)' }}>
                                {t('quarantine.quarantinePath')}:
                              </strong>{' '}
                              {item.quarantine_path}
                            </div>
                            {item.restored_path && (
                              <div
                                className="truncate font-mono"
                                style={{ color: 'var(--status-success)' }}
                                title={item.restored_path}
                              >
                                <strong>{t('quarantine.restoredPath')}:</strong>{' '}
                                {item.restored_path}
                              </div>
                            )}
                          </div>
                        </div>

                        <div className="shrink-0">
                          {item.status === 'quarantined' ? (
                            <button
                              type="button"
                              disabled={restoringItemId === item.id || restoringBatch}
                              onClick={() => handleRestoreItem(item.id)}
                              className="btn-secondary inline-flex items-center gap-1.5 px-3 py-1.5 text-xs font-medium"
                            >
                              <RotateCcw className="h-3.5 w-3.5" />
                              {t('quarantine.restoreItemBtn')}
                            </button>
                          ) : (
                            <span
                              className="inline-flex items-center gap-1 text-xs font-medium"
                              style={{ color: 'var(--status-success)' }}
                            >
                              <CheckCircle2 className="h-3.5 w-3.5" />
                              {t(`status.${item.status}`)}
                            </span>
                          )}
                        </div>
                      </div>
                    );
                  })}
                </div>

                {/* Pagination */}
                {detail.total_pages > 1 && (
                  <div
                    className="flex items-center justify-between px-5 py-3"
                    style={{ borderTop: '1px solid var(--border-subtle)' }}
                  >
                    <span className="text-xs" style={{ color: 'var(--text-secondary)' }}>
                      {t('common.page', { page: detail.page, total: detail.total_pages })}
                    </span>
                    <div className="flex gap-2">
                      <button
                        type="button"
                        disabled={page <= 1}
                        onClick={() => setPage((p) => Math.max(1, p - 1))}
                        className="btn-secondary px-3 py-1 text-xs"
                      >
                        {t('common.previous')}
                      </button>
                      <button
                        type="button"
                        disabled={page >= detail.total_pages}
                        onClick={() => setPage((p) => Math.min(detail.total_pages, p + 1))}
                        className="btn-secondary px-3 py-1 text-xs"
                      >
                        {t('common.next')}
                      </button>
                    </div>
                  </div>
                )}
              </div>
            )}
          </div>
        </div>
      )}
    </div>
  );
};

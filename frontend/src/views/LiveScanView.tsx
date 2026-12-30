import React, { useEffect, useMemo, useRef, useState } from 'react';
import {
  AlertTriangle,
  CheckCircle2,
  Layers,
  Loader2,
  Pause,
  Play,
  Radio,
  RotateCcw,
  Square,
} from 'lucide-react';
import { api, ApiError } from '../api/client';
import type { Job, ScanEvent } from '../api/types';
import { useI18n } from '../i18n/I18nProvider';
import { StatusBadge } from '../components/StatusBadge';

interface LiveScanViewProps {
  jobs: Job[];
  selectedJobId: string | null;
  onSelectJob: (jobId: string) => void;
  onRefreshJobs: () => Promise<void>;
  onOpenReview: (jobId: string) => void;
  onNotify: (message: string, tone?: 'success' | 'error' | 'info') => void;
}

const PIPELINE_STAGES = ['indexing', 'partial_hashing', 'full_hashing', 'auto_keep'] as const;

export const LiveScanView: React.FC<LiveScanViewProps> = ({
  jobs,
  selectedJobId,
  onSelectJob,
  onRefreshJobs,
  onOpenReview,
  onNotify,
}) => {
  const { t } = useI18n();
  const activeJob = useMemo(
    () => jobs.find((j) => j.id === selectedJobId) ?? jobs[0] ?? null,
    [jobs, selectedJobId],
  );

  const [eventData, setEventData] = useState<ScanEvent | null>(null);
  const [sseState, setSseState] = useState<'idle' | 'connected' | 'reconnecting'>('idle');
  const [actionBusy, setActionBusy] = useState(false);
  const [stopping, setStopping] = useState(false);
  const lastStatusRef = useRef<string | null>(null);

  useEffect(() => {
    setStopping(false);
    lastStatusRef.current = null;

    if (!activeJob) {
      setEventData(null);
      setSseState('idle');
      return;
    }

    const url = api.getJobEventsUrl(activeJob.id);
    const source = new EventSource(url);
    setSseState('reconnecting');

    const handleProgress = (raw: MessageEvent) => {
      try {
        const parsed = JSON.parse(raw.data) as ScanEvent;
        const prevStatus = lastStatusRef.current;
        lastStatusRef.current = parsed.status;
        setEventData(parsed);
        setSseState('connected');

        if (['completed', 'cancelled', 'failed', 'idle'].includes(parsed.status)) {
          setStopping(false);
        }

        // Only refresh jobs/logs when status actually transitions (avoid flooding
        // HTTP connections on every `running` progress tick during intense NAS I/O).
        if (
          prevStatus !== parsed.status &&
          ['completed', 'cancelled', 'failed', 'paused', 'running'].includes(parsed.status)
        ) {
          void onRefreshJobs();
        }
      } catch {
        // Ignore malformed SSE payload
      }
    };

    source.addEventListener('scan_progress', handleProgress as EventListener);
    source.onopen = () => setSseState('connected');
    source.onerror = () => setSseState('reconnecting');

    return () => {
      source.removeEventListener('scan_progress', handleProgress as EventListener);
      source.close();
    };
  }, [activeJob?.id]); // eslint-disable-line react-hooks/exhaustive-deps

  const currentStatus = eventData?.status ?? activeJob?.status ?? 'idle';
  const currentStage = eventData?.stage ?? currentStatus;
  const isStopping = stopping || currentStatus === 'stopping';

  // Fallback status poll ONLY while stopping, so the UI still converges to `cancelled`
  // cleanly even if the SSE connection briefly reconnects.
  useEffect(() => {
    if (!isStopping || !activeJob) return;
    if (['completed', 'cancelled', 'failed', 'idle'].includes(activeJob.status)) {
      setStopping(false);
      setEventData((prev) =>
        prev && prev.status === 'stopping'
          ? { ...prev, status: activeJob.status, stage: activeJob.status }
          : prev,
      );
      return;
    }
    const timer = window.setInterval(() => {
      void onRefreshJobs();
    }, 1000);
    return () => window.clearInterval(timer);
  }, [isStopping, activeJob?.id, activeJob?.status, onRefreshJobs]);

  const progressPct = useMemo(() => {
    if (!eventData) return currentStatus === 'completed' ? 100 : 0;
    if (eventData.status === 'completed') return 100;
    if (eventData.files_total > 0) {
      return Math.min(100, Math.round((eventData.files_processed / eventData.files_total) * 100));
    }
    if (eventData.stage === 'indexing' && eventData.files_scanned > 0) {
      return 25;
    }
    return 0;
  }, [eventData, currentStatus]);

  const runControl = async (action: 'start' | 'pause' | 'resume' | 'cancel') => {
    if (!activeJob) return;

    if (action === 'cancel') {
      if (isStopping) return;
      setStopping(true);
      try {
        const res = await api.cancelJob(activeJob.id);
        if (res.status === 'stopping') {
          setEventData((prev) =>
            prev
              ? {
                  ...prev,
                  status: 'stopping',
                  stage: 'stopping',
                  message: t('liveScan.stoppingNotice'),
                }
              : {
                  job_id: activeJob.id,
                  status: 'stopping',
                  stage: 'stopping',
                  files_scanned: 0,
                  files_unchanged: 0,
                  files_processed: 0,
                  files_total: 0,
                  errors_skipped: 0,
                  groups_found: 0,
                  message: t('liveScan.stoppingNotice'),
                  timestamp: Math.floor(Date.now() / 1000),
                },
          );
        } else {
          setStopping(false);
          await onRefreshJobs();
        }
      } catch (err) {
        setStopping(false);
        await onRefreshJobs();
        if (err instanceof ApiError && (err.status === 409 || err.status === 404)) {
          onNotify(t('liveScan.alreadyStoppedNotice'), 'info');
        } else {
          onNotify(err instanceof Error ? err.message : String(err), 'error');
        }
      }
      return;
    }

    setActionBusy(true);
    try {
      if (action === 'start') await api.startJob(activeJob.id);
      if (action === 'pause') await api.pauseJob(activeJob.id);
      if (action === 'resume') await api.resumeJob(activeJob.id);
      await onRefreshJobs();
    } catch (err) {
      onNotify(err instanceof Error ? err.message : String(err), 'error');
    } finally {
      setActionBusy(false);
    }
  };

  if (!activeJob) {
    return (
      <div className="space-y-4">
        <h1 className="m-0 text-2xl font-semibold tracking-tight" style={{ color: 'var(--text-primary)' }}>
          {t('liveScan.title')}
        </h1>
        <div className="surface-card p-10 text-center text-sm" style={{ color: 'var(--text-secondary)' }}>
          {t('liveScan.noJobs')}
        </div>
      </div>
    );
  }

  const stageTitle = t(`liveScan.stages.${currentStage}`);
  const activeStageIndex = PIPELINE_STAGES.indexOf(
    currentStage as (typeof PIPELINE_STAGES)[number],
  );

  return (
    <div className="space-y-6">
      {/* Header + Job selector */}
      <div className="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
        <div>
          <h1 className="m-0 text-2xl font-semibold tracking-tight" style={{ color: 'var(--text-primary)' }}>
            {t('liveScan.title')}
          </h1>
          <p className="m-0 mt-1 text-sm" style={{ color: 'var(--text-secondary)' }}>
            {t('liveScan.subtitle')}
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-3">
          <span
            className="inline-flex items-center gap-1.5 rounded-full px-3 py-1 text-xs font-medium"
            style={{
              backgroundColor:
                sseState === 'connected'
                  ? 'var(--status-success-soft)'
                  : 'var(--bg-subtle)',
              color:
                sseState === 'connected'
                  ? 'var(--status-success)'
                  : 'var(--text-secondary)',
            }}
          >
            <Radio className="h-3.5 w-3.5" />
            {sseState === 'connected'
              ? t('liveScan.sseConnected')
              : sseState === 'reconnecting'
                ? t('liveScan.sseReconnecting')
                : t('liveScan.sseIdle')}
          </span>

          <select
            value={activeJob.id}
            onChange={(e) => onSelectJob(e.target.value)}
            aria-label={t('common.selectJob')}
            className="input-field px-3 py-2 text-sm font-medium"
          >
            {jobs.map((j) => (
              <option key={j.id} value={j.id}>
                {j.name}
              </option>
            ))}
          </select>
        </div>
      </div>

      {/* Main progress card */}
      <div className="surface-card space-y-5 p-6">
        <div className="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
          <div>
            <div className="flex flex-wrap items-center gap-2.5">
              <h2 className="m-0 text-lg font-semibold" style={{ color: 'var(--text-primary)' }}>
                {activeJob.name}
              </h2>
              <StatusBadge
                status={currentStatus}
                pulse={currentStatus === 'running' || currentStatus === 'stopping'}
              />
              <span
                className="rounded-full px-2.5 py-0.5 text-xs font-medium"
                style={{ backgroundColor: 'var(--bg-subtle)', color: 'var(--text-secondary)' }}
              >
                {t(`profiles.${activeJob.throttle_profile}`)}
              </span>
            </div>
            <p className="m-0 mt-1 text-sm" style={{ color: 'var(--text-secondary)' }}>
              {t('liveScan.stageLabel')}:{' '}
              <strong style={{ color: 'var(--text-primary)', fontWeight: 500 }}>
                {stageTitle}
              </strong>
            </p>
          </div>

          {/* Controls: Start / Pause / Resume / Cancel */}
          <div className="flex flex-wrap items-center gap-2">
            {(currentStatus === 'idle' ||
              currentStatus === 'completed' ||
              currentStatus === 'cancelled' ||
              currentStatus === 'failed') && (
              <button
                type="button"
                disabled={actionBusy}
                onClick={() => runControl('start')}
                className="btn-primary inline-flex items-center gap-1.5 px-4 py-2 text-sm font-medium"
              >
                <Play className="h-4 w-4" />
                {t('liveScan.start')}
              </button>
            )}

            {currentStatus === 'running' && !isStopping && (
              <button
                type="button"
                disabled={actionBusy}
                onClick={() => runControl('pause')}
                className="btn-secondary inline-flex items-center gap-1.5 px-4 py-2 text-sm font-medium"
              >
                <Pause className="h-4 w-4" />
                {t('liveScan.pause')}
              </button>
            )}

            {currentStatus === 'paused' && !isStopping && (
              <button
                type="button"
                disabled={actionBusy}
                onClick={() => runControl('resume')}
                className="btn-primary inline-flex items-center gap-1.5 px-4 py-2 text-sm font-medium"
              >
                <RotateCcw className="h-4 w-4" />
                {t('liveScan.resume')}
              </button>
            )}

            {(currentStatus === 'running' || currentStatus === 'paused' || isStopping) && (
              <button
                type="button"
                disabled={actionBusy || isStopping}
                onClick={() => runControl('cancel')}
                className="btn-danger inline-flex items-center gap-1.5 px-4 py-2 text-sm font-medium disabled:opacity-70"
              >
                {isStopping ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <Square className="h-3.5 w-3.5" />
                )}
                {isStopping ? t('liveScan.stopping') : t('liveScan.cancel')}
              </button>
            )}

            {(currentStatus === 'completed' || (eventData?.groups_found ?? 0) > 0) && (
              <button
                type="button"
                onClick={() => onOpenReview(activeJob.id)}
                className="btn-secondary inline-flex items-center gap-1.5 px-4 py-2 text-sm font-medium"
              >
                <Layers className="h-4 w-4" />
                {t('liveScan.openReview')}
              </button>
            )}
          </div>
        </div>

        {/* Progress Bar */}
        <div className="space-y-2">
          <div className="flex items-center justify-between text-xs">
            <span style={{ color: 'var(--text-secondary)' }}>{t('liveScan.progress')}</span>
            <span className="font-semibold tabular-nums" style={{ color: 'var(--text-primary)' }}>
              {eventData && eventData.files_total > 0
                ? `${eventData.files_processed} / ${eventData.files_total} (${progressPct}%)`
                : `${progressPct}%`}
            </span>
          </div>
          <div
            className="h-3 w-full overflow-hidden rounded-full"
            style={{ backgroundColor: 'var(--bg-subtle)' }}
          >
            <div
              className="h-full rounded-full transition-all duration-300"
              style={{
                width: `${progressPct}%`,
                backgroundColor:
                  currentStatus === 'failed'
                    ? 'var(--status-danger)'
                    : currentStatus === 'completed'
                      ? 'var(--status-success)'
                      : currentStatus === 'paused' || currentStatus === 'stopping'
                        ? 'var(--status-warning)'
                        : 'var(--accent-primary)',
              }}
            />
          </div>
        </div>

        {/* 4-Stage Pipeline Indicator */}
        <div className="grid gap-2 sm:grid-cols-4">
          {PIPELINE_STAGES.map((stage, idx) => {
            const isCompleted =
              currentStatus === 'completed' ||
              (activeStageIndex >= 0 && idx < activeStageIndex);
            const isCurrent = currentStage === stage && currentStatus === 'running';
            return (
              <div
                key={stage}
                className="rounded-xl border px-3 py-2.5 text-xs transition-all"
                style={{
                  backgroundColor: isCurrent
                    ? 'var(--accent-primary-soft)'
                    : isCompleted
                      ? 'var(--status-success-soft)'
                      : 'var(--bg-canvas)',
                  borderColor: isCurrent
                    ? 'var(--accent-primary)'
                    : isCompleted
                      ? 'var(--status-success)'
                      : 'var(--border-subtle)',
                  color: isCurrent
                    ? 'var(--accent-primary)'
                    : isCompleted
                      ? 'var(--status-success)'
                      : 'var(--text-secondary)',
                }}
              >
                <div className="flex items-center gap-1.5 font-semibold">
                  {isCompleted && <CheckCircle2 className="h-3.5 w-3.5 shrink-0" />}
                  <span className="truncate">{t(`liveScan.stages.${stage}`)}</span>
                </div>
              </div>
            );
          })}
        </div>

        {/* Counters */}
        <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-5">
          {[
            { label: t('liveScan.filesScanned'), value: eventData?.files_scanned ?? 0 },
            { label: t('liveScan.filesUnchanged'), value: eventData?.files_unchanged ?? 0 },
            {
              label: t('liveScan.filesProcessed'),
              value:
                eventData && eventData.files_total > 0
                  ? `${eventData.files_processed}/${eventData.files_total}`
                  : eventData?.files_processed ?? 0,
            },
            {
              label: t('liveScan.errorsSkipped'),
              value: eventData?.errors_skipped ?? 0,
              tone: (eventData?.errors_skipped ?? 0) > 0 ? 'warning' : 'normal',
            },
            {
              label: t('liveScan.groupsFound'),
              value: eventData?.groups_found ?? 0,
              tone: (eventData?.groups_found ?? 0) > 0 ? 'accent' : 'normal',
            },
          ].map((stat) => (
            <div
              key={stat.label}
              className="rounded-xl border p-3.5"
              style={{
                backgroundColor: 'var(--bg-canvas)',
                borderColor: 'var(--border-subtle)',
              }}
            >
              <div className="text-xs" style={{ color: 'var(--text-secondary)' }}>
                {stat.label}
              </div>
              <div
                className="mt-1 text-xl font-semibold tabular-nums"
                style={{
                  color:
                    stat.tone === 'warning'
                      ? 'var(--status-warning)'
                      : stat.tone === 'accent'
                        ? 'var(--accent-primary)'
                        : 'var(--text-primary)',
                }}
              >
                {stat.value}
              </div>
            </div>
          ))}
        </div>

        {/* Live Activity & Error isolation banner */}
        <div className="flex flex-col gap-2.5 sm:flex-row sm:items-center sm:justify-between">
          {eventData?.message ? (
            <div className="text-xs" style={{ color: 'var(--text-secondary)' }}>
              <span className="font-medium" style={{ color: 'var(--text-primary)' }}>
                {t('liveScan.liveMessage')}:
              </span>{' '}
              {eventData.message}
            </div>
          ) : (
            <div />
          )}

          <div
            className="inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs"
            style={{
              backgroundColor:
                (eventData?.errors_skipped ?? 0) > 0
                  ? 'var(--status-warning-soft)'
                  : 'var(--bg-subtle)',
              color:
                (eventData?.errors_skipped ?? 0) > 0
                  ? 'var(--status-warning)'
                  : 'var(--text-secondary)',
            }}
          >
            {(eventData?.errors_skipped ?? 0) > 0 && <AlertTriangle className="h-3.5 w-3.5" />}
            <span>
              {(eventData?.errors_skipped ?? 0) > 0
                ? t('liveScan.errorsIsolatedNote')
                : t('liveScan.noErrorsNote')}
            </span>
          </div>
        </div>
      </div>
    </div>
  );
};

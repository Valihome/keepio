import React from 'react';
import { useI18n } from '../i18n/I18nProvider';

type BadgeTone = 'neutral' | 'accent' | 'success' | 'warning' | 'danger';

const STATUS_TONE: Record<string, BadgeTone> = {
  idle: 'neutral',
  running: 'accent',
  paused: 'warning',
  stopping: 'warning',
  completed: 'success',
  cancelled: 'neutral',
  failed: 'danger',
  pending: 'warning',
  resolved: 'success',
  ignored: 'neutral',
  quarantined: 'warning',
  restored: 'success',
  purged: 'neutral',
  KEEP: 'success',
  QUARANTINE: 'warning',
};

function toneStyles(tone: BadgeTone): React.CSSProperties {
  switch (tone) {
    case 'accent':
      return {
        backgroundColor: 'var(--accent-primary-soft)',
        color: 'var(--accent-primary)',
      };
    case 'success':
      return {
        backgroundColor: 'var(--status-success-soft)',
        color: 'var(--status-success)',
      };
    case 'warning':
      return {
        backgroundColor: 'var(--status-warning-soft)',
        color: 'var(--status-warning)',
      };
    case 'danger':
      return {
        backgroundColor: 'var(--status-danger-soft)',
        color: 'var(--status-danger)',
      };
    default:
      return {
        backgroundColor: 'var(--bg-subtle)',
        color: 'var(--text-secondary)',
      };
  }
}

interface StatusBadgeProps {
  status: string;
  label?: string;
  pulse?: boolean;
}

export const StatusBadge: React.FC<StatusBadgeProps> = ({ status, label, pulse }) => {
  const { t } = useI18n();
  const tone = STATUS_TONE[status] ?? 'neutral';
  const translated =
    label ??
    (status === 'KEEP'
      ? t('review.keepBadge')
      : status === 'QUARANTINE'
        ? t('review.quarantineBadge')
        : t(`status.${status}`));

  return (
    <span
      className="inline-flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-xs font-medium whitespace-nowrap"
      style={toneStyles(tone)}
    >
      {pulse && (
        <span
          className="h-1.5 w-1.5 animate-pulse rounded-full"
          style={{ backgroundColor: 'currentColor' }}
        />
      )}
      {translated}
    </span>
  );
};

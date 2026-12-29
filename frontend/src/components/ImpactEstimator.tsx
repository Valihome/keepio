import React, { useMemo } from 'react';
import { Gauge, ShieldCheck, Cpu } from 'lucide-react';
import type { JobFolderInput, ThrottleProfile } from '../api/types';
import { useI18n } from '../i18n/I18nProvider';

interface ImpactEstimatorProps {
  profile: ThrottleProfile;
  folders: JobFolderInput[];
  cpuCores: number;
}

interface MetricBar {
  key: string;
  label: string;
  score: number; // 0..100
  levelLabel: string;
  barColor: string;
  icon: React.ReactNode;
}

export const ImpactEstimator: React.FC<ImpactEstimatorProps> = ({
  profile,
  folders,
  cpuCores,
}) => {
  const { t } = useI18n();

  const estimate = useMemo(() => {
    const validFolders = folders.filter((f) => f.path.trim().length > 0);
    const totalFolders = Math.max(validFolders.length, folders.length);
    const readOnlyCount = folders.filter((f) => Boolean(f.is_read_only)).length;
    const allReadOnly = totalFolders > 0 && readOnlyCount === totalFolders;
    const distinctPriorities = new Set(folders.map((f) => f.priority ?? 10)).size;

    let speedScore = 35;
    let loadScore = 20;
    let safetyScore = 88;
    const reasons: string[] = [];

    if (profile === 'silent') {
      speedScore = 32;
      loadScore = 18;
      safetyScore += 4;
      reasons.push(t('dashboard.estimator.reasonSilent'));
    } else if (profile === 'balanced') {
      speedScore = 66;
      loadScore = 48;
      reasons.push(t('dashboard.estimator.reasonBalanced'));
    } else {
      speedScore = 95;
      loadScore = 86;
      safetyScore -= 3;
      reasons.push(t('dashboard.estimator.reasonTurbo', { cores: Math.max(1, cpuCores) }));
    }

    if (allReadOnly) {
      safetyScore = 100;
      reasons.push(t('dashboard.estimator.reasonReadOnlyAll'));
    } else if (readOnlyCount > 0) {
      safetyScore = Math.min(100, safetyScore + 10);
      reasons.push(t('dashboard.estimator.reasonReadOnlySome', { count: readOnlyCount }));
    } else {
      safetyScore = Math.max(82, safetyScore - 4);
      reasons.push(t('dashboard.estimator.reasonNoReadOnly'));
    }

    if (distinctPriorities > 1) {
      safetyScore = Math.min(100, safetyScore + 3);
      reasons.push(t('dashboard.estimator.reasonPrioritySpread'));
    }

    if (totalFolders > 1) {
      reasons.push(t('dashboard.estimator.reasonMultiFolders', { count: totalFolders }));
    }

    const levelFor = (val: number) => {
      if (val >= 95) return t('dashboard.estimator.maximum');
      if (val >= 68) return t('dashboard.estimator.high');
      if (val >= 38) return t('dashboard.estimator.medium');
      return t('dashboard.estimator.low');
    };

    const loadColor =
      loadScore <= 30
        ? 'var(--status-success)'
        : loadScore <= 60
          ? 'var(--status-warning)'
          : 'var(--status-danger)';

    const bars: MetricBar[] = [
      {
        key: 'speed',
        label: t('dashboard.estimator.speed'),
        score: speedScore,
        levelLabel: levelFor(speedScore),
        barColor: 'var(--accent-primary)',
        icon: <Gauge className="h-3.5 w-3.5" />,
      },
      {
        key: 'load',
        label: t('dashboard.estimator.load'),
        score: loadScore,
        levelLabel: levelFor(loadScore),
        barColor: loadColor,
        icon: <Cpu className="h-3.5 w-3.5" />,
      },
      {
        key: 'safety',
        label: t('dashboard.estimator.safety'),
        score: safetyScore,
        levelLabel: levelFor(safetyScore),
        barColor: 'var(--status-success)',
        icon: <ShieldCheck className="h-3.5 w-3.5" />,
      },
    ];

    return { bars, reasons };
  }, [profile, folders, cpuCores, t]);

  return (
    <div
      className="rounded-2xl border p-4"
      style={{
        backgroundColor: 'var(--bg-canvas)',
        borderColor: 'var(--border-subtle)',
      }}
    >
      <div className="mb-3 flex items-center justify-between gap-2">
        <div>
          <h4 className="m-0 text-sm font-semibold" style={{ color: 'var(--text-primary)' }}>
            {t('dashboard.estimator.title')}
          </h4>
          <p className="m-0 mt-0.5 text-xs" style={{ color: 'var(--text-secondary)' }}>
            {t('dashboard.estimator.subtitle')}
          </p>
        </div>
      </div>

      <div className="grid gap-3 sm:grid-cols-3">
        {estimate.bars.map((bar) => (
          <div
            key={bar.key}
            className="rounded-xl border p-3"
            style={{
              backgroundColor: 'var(--bg-surface)',
              borderColor: 'var(--border-subtle)',
            }}
          >
            <div className="mb-2 flex items-center justify-between text-xs">
              <span
                className="inline-flex items-center gap-1.5 font-medium"
                style={{ color: 'var(--text-secondary)' }}
              >
                {bar.icon}
                {bar.label}
              </span>
              <span className="font-semibold" style={{ color: 'var(--text-primary)' }}>
                {bar.levelLabel}
              </span>
            </div>
            <div
              className="h-2 w-full overflow-hidden rounded-full"
              style={{ backgroundColor: 'var(--bg-subtle)' }}
            >
              <div
                className="h-full rounded-full transition-all duration-300"
                style={{
                  width: `${bar.score}%`,
                  backgroundColor: bar.barColor,
                }}
              />
            </div>
          </div>
        ))}
      </div>

      <div className="mt-3 pt-3" style={{ borderTop: '1px solid var(--border-subtle)' }}>
        <p
          className="m-0 mb-1.5 text-[11px] font-semibold tracking-wide uppercase"
          style={{ color: 'var(--text-tertiary)' }}
        >
          {t('dashboard.estimator.reasonsTitle')}
        </p>
        <ul className="m-0 space-y-1 pl-4 text-xs leading-relaxed" style={{ color: 'var(--text-secondary)' }}>
          {estimate.reasons.map((reason, idx) => (
            <li key={idx}>{reason}</li>
          ))}
        </ul>
      </div>
    </div>
  );
};

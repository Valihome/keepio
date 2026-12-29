import React, { useState } from 'react';
import { Check, Clock, Cpu, Globe, Palette, Server, Sliders } from 'lucide-react';
import type { HealthResponse, ThrottleProfile } from '../api/types';
import { useI18n, type Language } from '../i18n/I18nProvider';
import { useTheme } from '../theme/ThemeProvider';
import type { ThemeId } from '../theme/themeRegistry';

interface SettingsViewProps {
  defaultProfile: ThrottleProfile;
  logRetentionDays: number;
  health: HealthResponse | null;
  onUpdateSettings: (patch: {
    theme?: ThemeId;
    language?: Language;
    throttle_profile?: ThrottleProfile;
    log_retention_days?: number;
  }) => Promise<void>;
}

export const SettingsView: React.FC<SettingsViewProps> = ({
  defaultProfile,
  logRetentionDays,
  health,
  onUpdateSettings,
}) => {
  const { t, language } = useI18n();
  const { theme, themes } = useTheme();
  const [saving, setSaving] = useState(false);

  const coreThemes = themes.filter((th) => th.category === 'core');
  const extendedThemes = themes.filter((th) => th.category === 'extended');

  const handlePatch = async (patch: {
    theme?: ThemeId;
    language?: Language;
    throttle_profile?: ThrottleProfile;
    log_retention_days?: number;
  }) => {
    setSaving(true);
    try {
      await onUpdateSettings(patch);
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="space-y-6">
      <div>
        <h1 className="m-0 text-2xl font-semibold tracking-tight" style={{ color: 'var(--text-primary)' }}>
          {t('settings.title')}
        </h1>
        <p className="m-0 mt-1 text-sm" style={{ color: 'var(--text-secondary)' }}>
          {t('settings.subtitle')}
        </p>
      </div>

      {/* Theme Selector */}
      <section className="surface-card space-y-4 p-5">
        <div className="flex items-start gap-3">
          <div
            className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl"
            style={{ backgroundColor: 'var(--accent-primary-soft)', color: 'var(--accent-primary)' }}
          >
            <Palette className="h-4 w-4" />
          </div>
          <div>
            <h2 className="m-0 text-base font-semibold" style={{ color: 'var(--text-primary)' }}>
              {t('settings.appearanceTitle')}
            </h2>
            <p className="m-0 mt-0.5 text-xs" style={{ color: 'var(--text-secondary)' }}>
              {t('settings.appearanceDesc')}
            </p>
          </div>
        </div>

        <div className="space-y-3">
          <div>
            <div className="mb-2 text-[11px] font-semibold uppercase tracking-wide" style={{ color: 'var(--text-tertiary)' }}>
              {t('settings.coreThemes')}
            </div>
            <div className="grid gap-2.5 sm:grid-cols-3">
              {coreThemes.map((item) => {
                const active = theme === item.id;
                return (
                  <button
                    key={item.id}
                    type="button"
                    disabled={saving}
                    onClick={() => handlePatch({ theme: item.id })}
                    className="flex items-center justify-between rounded-xl border p-3.5 text-left transition-all"
                    style={{
                      backgroundColor: active ? 'var(--accent-primary-soft)' : 'var(--bg-canvas)',
                      borderColor: active ? 'var(--accent-primary)' : 'var(--border-subtle)',
                    }}
                  >
                    <div className="flex items-center gap-3">
                      <div className="flex -space-x-1">
                        {item.swatches.map((hex, i) => (
                          <span
                            key={i}
                            className="h-4 w-4 rounded-full border"
                            style={{ backgroundColor: hex, borderColor: 'var(--border-strong)' }}
                          />
                        ))}
                      </div>
                      <span
                        className="text-sm font-medium"
                        style={{
                          color: active ? 'var(--accent-primary)' : 'var(--text-primary)',
                        }}
                      >
                        {t(`settings.themeNames.${item.id}`)}
                      </span>
                    </div>
                    {active && <Check className="h-4 w-4" style={{ color: 'var(--accent-primary)' }} />}
                  </button>
                );
              })}
            </div>
          </div>

          <div>
            <div className="mb-2 text-[11px] font-semibold uppercase tracking-wide" style={{ color: 'var(--text-tertiary)' }}>
              {t('settings.extendedThemes')}
            </div>
            <div className="grid gap-2.5 sm:grid-cols-3">
              {extendedThemes.map((item) => {
                const active = theme === item.id;
                return (
                  <button
                    key={item.id}
                    type="button"
                    disabled={saving}
                    onClick={() => handlePatch({ theme: item.id })}
                    className="flex items-center justify-between rounded-xl border p-3.5 text-left transition-all"
                    style={{
                      backgroundColor: active ? 'var(--accent-primary-soft)' : 'var(--bg-canvas)',
                      borderColor: active ? 'var(--accent-primary)' : 'var(--border-subtle)',
                    }}
                  >
                    <div className="flex items-center gap-3">
                      <div className="flex -space-x-1">
                        {item.swatches.map((hex, i) => (
                          <span
                            key={i}
                            className="h-4 w-4 rounded-full border"
                            style={{ backgroundColor: hex, borderColor: 'var(--border-strong)' }}
                          />
                        ))}
                      </div>
                      <span
                        className="text-sm font-medium"
                        style={{
                          color: active ? 'var(--accent-primary)' : 'var(--text-primary)',
                        }}
                      >
                        {t(`settings.themeNames.${item.id}`)}
                      </span>
                    </div>
                    {active && <Check className="h-4 w-4" style={{ color: 'var(--accent-primary)' }} />}
                  </button>
                );
              })}
            </div>
          </div>
        </div>
      </section>

      {/* Language Selector */}
      <section className="surface-card space-y-4 p-5">
        <div className="flex items-start gap-3">
          <div
            className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl"
            style={{ backgroundColor: 'var(--accent-primary-soft)', color: 'var(--accent-primary)' }}
          >
            <Globe className="h-4 w-4" />
          </div>
          <div>
            <h2 className="m-0 text-base font-semibold" style={{ color: 'var(--text-primary)' }}>
              {t('settings.languageTitle')}
            </h2>
            <p className="m-0 mt-0.5 text-xs" style={{ color: 'var(--text-secondary)' }}>
              {t('settings.languageDesc')}
            </p>
          </div>
        </div>

        <div className="grid gap-2.5 sm:grid-cols-2">
          {(
            [
              { code: 'ro', label: t('settings.langRo') },
              { code: 'en', label: t('settings.langEn') },
            ] as const
          ).map((item) => {
            const active = language === item.code;
            return (
              <button
                key={item.code}
                type="button"
                disabled={saving}
                onClick={() => handlePatch({ language: item.code })}
                className="flex items-center justify-between rounded-xl border px-4 py-3 text-left transition-all"
                style={{
                  backgroundColor: active ? 'var(--accent-primary-soft)' : 'var(--bg-canvas)',
                  borderColor: active ? 'var(--accent-primary)' : 'var(--border-subtle)',
                }}
              >
                <span
                  className="text-sm font-medium"
                  style={{ color: active ? 'var(--accent-primary)' : 'var(--text-primary)' }}
                >
                  {item.label}
                </span>
                {active && <Check className="h-4 w-4" style={{ color: 'var(--accent-primary)' }} />}
              </button>
            );
          })}
        </div>
      </section>

      {/* Default Throttle Profile */}
      <section className="surface-card space-y-4 p-5">
        <div className="flex items-start gap-3">
          <div
            className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl"
            style={{ backgroundColor: 'var(--accent-primary-soft)', color: 'var(--accent-primary)' }}
          >
            <Sliders className="h-4 w-4" />
          </div>
          <div>
            <h2 className="m-0 text-base font-semibold" style={{ color: 'var(--text-primary)' }}>
              {t('settings.throttleTitle')}
            </h2>
            <p className="m-0 mt-0.5 text-xs" style={{ color: 'var(--text-secondary)' }}>
              {t('settings.throttleDesc')}
            </p>
          </div>
        </div>

        <div className="grid gap-2.5 sm:grid-cols-3">
          {(['silent', 'balanced', 'turbo'] as const).map((opt) => {
            const active = defaultProfile === opt;
            return (
              <button
                key={opt}
                type="button"
                disabled={saving}
                onClick={() => handlePatch({ throttle_profile: opt })}
                className="rounded-xl border p-3.5 text-left transition-all"
                style={{
                  backgroundColor: active ? 'var(--accent-primary-soft)' : 'var(--bg-canvas)',
                  borderColor: active ? 'var(--accent-primary)' : 'var(--border-subtle)',
                }}
              >
                <div className="flex items-center justify-between">
                  <span
                    className="text-sm font-semibold"
                    style={{ color: active ? 'var(--accent-primary)' : 'var(--text-primary)' }}
                  >
                    {t(`profiles.${opt}`)}
                  </span>
                  {active && <Check className="h-4 w-4" style={{ color: 'var(--accent-primary)' }} />}
                </div>
                <p className="m-0 mt-1 text-xs" style={{ color: 'var(--text-secondary)' }}>
                  {t(`profiles.${opt}Desc`)}
                </p>
              </button>
            );
          })}
        </div>
      </section>

      {/* Activity Log Auto-Pruning Retention */}
      <section className="surface-card space-y-4 p-5">
        <div className="flex items-start gap-3">
          <div
            className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl"
            style={{ backgroundColor: 'var(--accent-primary-soft)', color: 'var(--accent-primary)' }}
          >
            <Clock className="h-4 w-4" />
          </div>
          <div>
            <h2 className="m-0 text-base font-semibold" style={{ color: 'var(--text-primary)' }}>
              {t('settings.retentionTitle')}
            </h2>
            <p className="m-0 mt-0.5 text-xs leading-relaxed" style={{ color: 'var(--text-secondary)' }}>
              {t('settings.retentionDesc')}
            </p>
          </div>
        </div>

        <div className="grid gap-2.5 sm:grid-cols-3">
          {([7, 30, 90] as const).map((days) => {
            const active = logRetentionDays === days;
            return (
              <button
                key={days}
                type="button"
                disabled={saving}
                onClick={() => handlePatch({ log_retention_days: days })}
                className="rounded-xl border p-3.5 text-left transition-all"
                style={{
                  backgroundColor: active ? 'var(--accent-primary-soft)' : 'var(--bg-canvas)',
                  borderColor: active ? 'var(--accent-primary)' : 'var(--border-subtle)',
                }}
              >
                <div className="flex items-center justify-between">
                  <span
                    className="text-sm font-semibold"
                    style={{ color: active ? 'var(--accent-primary)' : 'var(--text-primary)' }}
                  >
                    {t('settings.retentionDays', { days })}
                  </span>
                  {active && <Check className="h-4 w-4" style={{ color: 'var(--accent-primary)' }} />}
                </div>
                <p className="m-0 mt-1 text-xs" style={{ color: 'var(--text-secondary)' }}>
                  {t(`settings.retentionHint${days}`)}
                </p>
              </button>
            );
          })}
        </div>
      </section>

      {/* System / Backend Info */}
      <section className="surface-card p-5">
        <div className="mb-3 flex items-center gap-2">
          <Server className="h-4 w-4" style={{ color: 'var(--accent-primary)' }} />
          <h2 className="m-0 text-base font-semibold" style={{ color: 'var(--text-primary)' }}>
            {t('settings.systemInfoTitle')}
          </h2>
        </div>

        <div className="grid gap-3 sm:grid-cols-3">
          <div
            className="rounded-xl border p-3"
            style={{ backgroundColor: 'var(--bg-canvas)', borderColor: 'var(--border-subtle)' }}
          >
            <div className="text-xs" style={{ color: 'var(--text-secondary)' }}>
              Backend API
            </div>
            <div
              className="mt-1 text-sm font-semibold"
              style={{ color: health ? 'var(--status-success)' : 'var(--status-danger)' }}
            >
              {health ? `${t('app.backendConnected')} (v${health.version})` : t('app.backendOffline')}
            </div>
          </div>

          <div
            className="rounded-xl border p-3"
            style={{ backgroundColor: 'var(--bg-canvas)', borderColor: 'var(--border-subtle)' }}
          >
            <div className="text-xs" style={{ color: 'var(--text-secondary)' }}>
              Hardware
            </div>
            <div
              className="mt-1 inline-flex items-center gap-1.5 text-sm font-semibold"
              style={{ color: 'var(--text-primary)' }}
            >
              <Cpu className="h-3.5 w-3.5" />
              {health ? t('app.cores', { count: health.cpu_cores }) : '—'}
            </div>
          </div>

          <div
            className="rounded-xl border p-3"
            style={{ backgroundColor: 'var(--bg-canvas)', borderColor: 'var(--border-subtle)' }}
          >
            <div className="text-xs" style={{ color: 'var(--text-secondary)' }}>
              Runtime Mode
            </div>
            <div className="mt-1 text-sm font-semibold" style={{ color: 'var(--text-primary)' }}>
              {health
                ? health.runtime_mode === 'docker'
                  ? t('app.modeDocker')
                  : t('app.modeDesktop')
                : '—'}
            </div>
          </div>
        </div>
      </section>
    </div>
  );
};

import React, { useState } from 'react';
import { AlertCircle, Eye, EyeOff, Lock, Monitor, Moon, ShieldCheck, Sun } from 'lucide-react';
import { api, ApiError } from '../api/client';
import { useI18n } from '../i18n/I18nProvider';
import { useTheme } from '../theme/ThemeProvider';
import type { ThemeId } from '../theme/themeRegistry';

interface LoginScreenProps {
  onAuthenticated: () => void;
}

export const LoginScreen: React.FC<LoginScreenProps> = ({ onAuthenticated }) => {
  const { t, language, setLanguage } = useI18n();
  const { theme, setTheme } = useTheme();
  const [password, setPassword] = useState('');
  const [showPassword, setShowPassword] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const cycleQuickTheme = () => {
    const order: ThemeId[] = ['system', 'light', 'dark'];
    const idx = order.indexOf(theme);
    const next = order[(idx + 1) % order.length];
    setTheme(next);
  };

  const handleSubmit = async (event: React.FormEvent) => {
    event.preventDefault();
    if (!password || submitting) return;

    setSubmitting(true);
    setError(null);
    try {
      await api.login(password);
      setPassword('');
      onAuthenticated();
    } catch (err) {
      if (err instanceof ApiError) {
        if (err.status === 401) {
          setError(t('auth.invalidPassword'));
        } else if (err.status === 429) {
          setError(t('auth.rateLimited'));
        } else {
          setError(err.message);
        }
      } else {
        setError(t('auth.genericError'));
      }
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div
      className="relative flex min-h-screen flex-col items-center justify-center px-4 py-10"
      style={{ backgroundColor: 'var(--bg-canvas)' }}
    >
      {/* Discrete Theme & Language controls */}
      <div className="fixed top-4 right-4 flex items-center gap-2">
        <button
          type="button"
          onClick={() => setLanguage(language === 'ro' ? 'en' : 'ro')}
          className="btn-secondary px-2.5 py-1.5 text-xs font-semibold uppercase"
          title={t('settings.languageTitle')}
        >
          {language}
        </button>
        <button
          type="button"
          onClick={cycleQuickTheme}
          className="btn-secondary inline-flex items-center gap-1.5 px-2.5 py-1.5 text-xs font-medium"
          title={t('settings.appearanceTitle')}
        >
          {theme === 'light' ? (
            <Sun className="h-3.5 w-3.5" />
          ) : theme === 'dark' ? (
            <Moon className="h-3.5 w-3.5" />
          ) : (
            <Monitor className="h-3.5 w-3.5" />
          )}
          <span className="hidden sm:inline">{t(`settings.themeNames.${theme}`)}</span>
        </button>
      </div>

      {/* Centered Apple-Style Login Card */}
      <div className="surface-elevated w-full max-w-sm p-7 sm:p-8">
        <div className="flex flex-col items-center text-center">
          <div className="relative mb-4">
            <div
              className="flex h-12 w-12 items-center justify-center rounded-2xl text-lg font-bold shadow-sm"
              style={{
                backgroundColor: 'var(--accent-primary)',
                color: 'var(--text-on-accent)',
              }}
            >
              K
            </div>
            <span
              className="absolute -right-1 -bottom-1 flex h-5 w-5 items-center justify-center rounded-full border"
              style={{
                backgroundColor: 'var(--bg-surface)',
                borderColor: 'var(--border-subtle)',
                color: 'var(--text-primary)',
              }}
            >
              <Lock className="h-2.5 w-2.5" />
            </span>
          </div>

          <h1
            className="m-0 text-xl font-semibold tracking-tight"
            style={{ color: 'var(--text-primary)' }}
          >
            {t('auth.loginTitle')}
          </h1>
          <p className="m-0 mt-1.5 text-sm leading-snug" style={{ color: 'var(--text-secondary)' }}>
            {t('auth.loginSubtitle')}
          </p>
        </div>

        <form onSubmit={handleSubmit} className="mt-6 space-y-4">
          {error && (
            <div
              role="alert"
              className="flex items-start gap-2 rounded-xl border px-3.5 py-2.5 text-xs font-medium leading-snug"
              style={{
                backgroundColor: 'var(--status-danger-soft)',
                borderColor: 'var(--status-danger)',
                color: 'var(--status-danger)',
              }}
            >
              <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
              <span>{error}</span>
            </div>
          )}

          <div>
            <label
              htmlFor="keepio-login-password"
              className="mb-1.5 block text-xs font-medium"
              style={{ color: 'var(--text-secondary)' }}
            >
              {t('auth.passwordLabel')}
            </label>
            <div className="relative">
              <input
                id="keepio-login-password"
                type={showPassword ? 'text' : 'password'}
                value={password}
                onChange={(e) => {
                  setPassword(e.target.value);
                  if (error) setError(null);
                }}
                placeholder={t('auth.passwordPlaceholder')}
                autoComplete="current-password"
                autoFocus
                disabled={submitting}
                className="input-field w-full py-2.5 pr-10 pl-3.5 text-sm"
              />
              <button
                type="button"
                onClick={() => setShowPassword((prev) => !prev)}
                tabIndex={-1}
                className="btn-ghost absolute top-1/2 right-1.5 -translate-y-1/2 p-1.5"
                aria-label={showPassword ? t('auth.hidePassword') : t('auth.showPassword')}
              >
                {showPassword ? <EyeOff className="h-4 w-4" /> : <Eye className="h-4 w-4" />}
              </button>
            </div>
          </div>

          <button
            type="submit"
            disabled={submitting || password.length === 0}
            className="btn-primary w-full py-2.5 text-sm font-medium disabled:opacity-50"
          >
            {submitting ? t('auth.signingIn') : t('auth.signInButton')}
          </button>
        </form>

        <div
          className="mt-6 flex items-center justify-center gap-1.5 pt-4 text-[11px]"
          style={{
            borderTop: '1px solid var(--border-subtle)',
            color: 'var(--text-tertiary)',
          }}
        >
          <ShieldCheck className="h-3.5 w-3.5 shrink-0" style={{ color: 'var(--status-success)' }} />
          <span>{t('auth.cookieNotice')}</span>
        </div>
      </div>
    </div>
  );
};

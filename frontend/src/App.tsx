import React, { useCallback, useEffect, useState } from 'react';
import {
  Activity,
  ArchiveRestore,
  BookOpen,
  LayoutDashboard,
  Layers,
  LogOut,
  Moon,
  ScrollText,
  Settings,
  ShieldCheck,
  Sun,
  Monitor,
  X,
} from 'lucide-react';
import { api, initApiClient, setUnauthorizedHandler } from './api/client';
import type {
  CreateJobInput,
  HealthResponse,
  Job,
  QuarantineBatchSummary,
  ThrottleProfile,
} from './api/types';
import { LoginScreen } from './components/LoginScreen';
import { useI18n, type Language } from './i18n/I18nProvider';
import { useTheme } from './theme/ThemeProvider';
import type { ThemeId } from './theme/themeRegistry';
import { DashboardView } from './views/DashboardView';
import { LiveScanView } from './views/LiveScanView';
import { ReviewView } from './views/ReviewView';
import { QuarantineView } from './views/QuarantineView';
import { ActivityLogView } from './views/ActivityLogView';
import { HelpView } from './views/HelpView';
import { SettingsView } from './views/SettingsView';

type NavTab = 'dashboard' | 'live' | 'review' | 'quarantine' | 'logs' | 'help' | 'settings';

interface ToastMessage {
  id: number;
  text: string;
  tone: 'success' | 'error' | 'info';
}

export const App: React.FC = () => {
  const { t, language, setLanguage, hydrateLanguage } = useI18n();
  const { theme, setTheme, hydrateTheme } = useTheme();

  const [authChecked, setAuthChecked] = useState(false);
  const [authEnabled, setAuthEnabled] = useState(false);
  const [authenticated, setAuthenticated] = useState(false);
  const [loggingOut, setLoggingOut] = useState(false);
  const [activeTab, setActiveTab] = useState<NavTab>('dashboard');
  const [health, setHealth] = useState<HealthResponse | null>(null);
  const [defaultProfile, setDefaultProfile] = useState<ThrottleProfile>('silent');
  const [logRetentionDays, setLogRetentionDays] = useState<number>(30);
  const [jobs, setJobs] = useState<Job[]>([]);
  const [batches, setBatches] = useState<QuarantineBatchSummary[]>([]);
  const [selectedJobId, setSelectedJobId] = useState<string | null>(null);
  const [logJobFilter, setLogJobFilter] = useState<string | null>(null);
  const [logWarnCount, setLogWarnCount] = useState(0);
  const [logErrorCount, setLogErrorCount] = useState(0);
  const [loadingJobs, setLoadingJobs] = useState(true);
  const [focusedHelpTopic, setFocusedHelpTopic] = useState<string | null>(null);
  const [toast, setToast] = useState<ToastMessage | null>(null);

  const notify = useCallback((text: string, tone: 'success' | 'error' | 'info' = 'info') => {
    setToast({ id: Date.now(), text, tone });
  }, []);

  useEffect(() => {
    if (!toast) return;
    const timer = window.setTimeout(() => setToast(null), 4500);
    return () => window.clearTimeout(timer);
  }, [toast]);

  const refreshJobs = useCallback(async () => {
    try {
      const list = await api.listJobs();
      setJobs(list);
      setSelectedJobId((prev) => {
        if (prev && list.some((j) => j.id === prev)) return prev;
        return list[0]?.id ?? null;
      });
    } catch {
      // Backend might be offline; status pill reflects this
    } finally {
      setLoadingJobs(false);
    }
  }, []);

  const refreshBatches = useCallback(async () => {
    try {
      const list = await api.listQuarantineBatches();
      setBatches(list);
    } catch {
      // Ignore while offline
    }
  }, []);

  const refreshLogCounts = useCallback(async () => {
    try {
      const res = await api.listLogs({ page: 1, limit: 1 });
      setLogWarnCount(res.warn_count);
      setLogErrorCount(res.error_count);
    } catch {
      // Ignore while offline
    }
  }, []);

  // Register global 401 handler so expired/revoked sessions redirect cleanly to LoginScreen.
  useEffect(() => {
    setUnauthorizedHandler(() => {
      setAuthEnabled(true);
      setAuthenticated(false);
      setJobs([]);
      setBatches([]);
      setLogWarnCount(0);
      setLogErrorCount(0);
    });
    return () => setUnauthorizedHandler(null);
  }, []);

  // Step 1: Initialize API base URL (Tauri IPC or relative Web/Docker) and check auth status.
  useEffect(() => {
    let active = true;
    (async () => {
      try {
        await initApiClient();
        const status = await api.getAuthStatus();
        if (!active) return;
        setAuthEnabled(status.auth_enabled);
        setAuthenticated(status.authenticated);
      } catch {
        // Backend offline — allow shell to render with offline status pill.
        if (!active) return;
        setAuthEnabled(false);
        setAuthenticated(true);
      } finally {
        if (active) setAuthChecked(true);
      }
    })();

    return () => {
      active = false;
    };
  }, []);

  // Step 2: Bootstrap protected data once authenticated (or when auth is disabled).
  useEffect(() => {
    if (!authChecked) return;
    if (authEnabled && !authenticated) return;

    let active = true;
    (async () => {
      try {
        const [h, settings] = await Promise.all([api.getHealth(), api.getSettings()]);
        if (!active) return;
        setHealth(h);
        hydrateTheme(settings.theme);
        hydrateLanguage(settings.language);
        setDefaultProfile(settings.throttle_profile);
        setLogRetentionDays(settings.log_retention_days ?? 30);
      } catch {
        if (active) setHealth(null);
      }
    })();

    void refreshJobs();
    void refreshBatches();
    void refreshLogCounts();

    return () => {
      active = false;
    };
  }, [
    authChecked,
    authEnabled,
    authenticated,
    hydrateLanguage,
    hydrateTheme,
    refreshJobs,
    refreshBatches,
    refreshLogCounts,
  ]);

  const handleAuthenticated = useCallback(() => {
    setAuthEnabled(true);
    setAuthenticated(true);
    setLoadingJobs(true);
  }, []);

  const handleLogout = useCallback(async () => {
    if (loggingOut) return;
    setLoggingOut(true);
    try {
      await api.logout();
    } catch {
      // Clear local session state even if network call fails.
    } finally {
      setAuthenticated(false);
      setJobs([]);
      setBatches([]);
      setLogWarnCount(0);
      setLogErrorCount(0);
      setToast(null);
      setLoggingOut(false);
    }
  }, [loggingOut]);

  const handleUpdateSettings = useCallback(
    async (patch: {
      theme?: ThemeId;
      language?: Language;
      throttle_profile?: ThrottleProfile;
      log_retention_days?: number;
    }) => {
      if (patch.theme) setTheme(patch.theme);
      if (patch.language) setLanguage(patch.language);
      if (patch.throttle_profile) setDefaultProfile(patch.throttle_profile);
      if (patch.log_retention_days !== undefined) setLogRetentionDays(patch.log_retention_days);

      try {
        const updated = await api.patchSettings(patch);
        hydrateTheme(updated.theme);
        hydrateLanguage(updated.language);
        setDefaultProfile(updated.throttle_profile);
        setLogRetentionDays(updated.log_retention_days ?? 30);
        notify(t('settings.savedNotice'), 'success');
      } catch {
        notify(t('settings.syncError'), 'error');
      }
    },
    [hydrateLanguage, hydrateTheme, notify, setLanguage, setTheme, t],
  );

  const handleCreateJob = async (input: CreateJobInput) => {
    const created = await api.createJob(input);
    await refreshJobs();
    setSelectedJobId(created.id);
  };

  const handleUpdateJob = async (id: string, input: CreateJobInput) => {
    await api.updateJob(id, input);
    await refreshJobs();
  };

  const handleDeleteJob = async (id: string) => {
    try {
      await api.deleteJob(id);
      await refreshJobs();
    } catch (err) {
      notify(err instanceof Error ? err.message : String(err), 'error');
    }
  };

  const handleStartScan = async (jobId: string) => {
    try {
      await api.startJob(jobId);
      setSelectedJobId(jobId);
      setActiveTab('live');
      await refreshJobs();
    } catch (err) {
      notify(err instanceof Error ? err.message : String(err), 'error');
    }
  };

  const handleOpenHelp = useCallback((topicId?: string) => {
    setFocusedHelpTopic(topicId ?? null);
    setActiveTab('help');
  }, []);

  const handleOpenLive = useCallback((jobId: string) => {
    setSelectedJobId(jobId);
    setActiveTab('live');
  }, []);

  const handleOpenReview = useCallback((jobId: string) => {
    setSelectedJobId(jobId);
    setActiveTab('review');
  }, []);

  const handleOpenJobLog = useCallback((jobId: string) => {
    setLogJobFilter(jobId);
    setActiveTab('logs');
  }, []);

  const handleClearFocusedTopic = useCallback(() => {
    setFocusedHelpTopic(null);
  }, []);

  const handleLogsSummaryChanged = useCallback((warnCount: number, errorCount: number) => {
    setLogWarnCount((prev) => (prev === warnCount ? prev : warnCount));
    setLogErrorCount((prev) => (prev === errorCount ? prev : errorCount));
  }, []);

  const handleRefreshJobsAndLogs = useCallback(async () => {
    await refreshJobs();
    await refreshLogCounts();
  }, [refreshJobs, refreshLogCounts]);

  const handleRefreshBatchesAndLogs = useCallback(async () => {
    await refreshBatches();
    await refreshLogCounts();
  }, [refreshBatches, refreshLogCounts]);

  const cycleQuickTheme = () => {
    const order: ThemeId[] = ['system', 'light', 'dark'];
    const idx = order.indexOf(theme);
    const next = order[(idx + 1) % order.length];
    void handleUpdateSettings({ theme: next });
  };

  const activeScanCount = jobs.filter((j) => j.status === 'running' || j.status === 'paused').length;
  const quarantinedBatchesCount = batches.filter((b) => b.quarantined_count > 0).length;
  const recentLogIssuesCount = logWarnCount + logErrorCount;

  const navItems: {
    id: NavTab;
    label: string;
    icon: React.ReactNode;
    badge?: number;
    badgeTone?: 'accent' | 'warning' | 'danger';
  }[] = [
    { id: 'dashboard', label: t('nav.dashboard'), icon: <LayoutDashboard className="h-4 w-4" /> },
    {
      id: 'live',
      label: t('nav.liveScan'),
      icon: <Activity className="h-4 w-4" />,
      badge: activeScanCount > 0 ? activeScanCount : undefined,
    },
    { id: 'review', label: t('nav.review'), icon: <Layers className="h-4 w-4" /> },
    {
      id: 'quarantine',
      label: t('nav.quarantine'),
      icon: <ArchiveRestore className="h-4 w-4" />,
      badge: quarantinedBatchesCount > 0 ? quarantinedBatchesCount : undefined,
    },
    {
      id: 'logs',
      label: t('nav.activityLog'),
      icon: <ScrollText className="h-4 w-4" />,
      badge: recentLogIssuesCount > 0 ? recentLogIssuesCount : undefined,
      badgeTone: logErrorCount > 0 ? 'danger' : 'warning',
    },
    { id: 'help', label: t('nav.help'), icon: <BookOpen className="h-4 w-4" /> },
    { id: 'settings', label: t('nav.settings'), icon: <Settings className="h-4 w-4" /> },
  ];

  if (!authChecked) {
    return (
      <div
        className="flex min-h-screen items-center justify-center text-sm"
        style={{ backgroundColor: 'var(--bg-canvas)', color: 'var(--text-secondary)' }}
      >
        {t('common.loading')}
      </div>
    );
  }

  if (authEnabled && !authenticated) {
    return <LoginScreen onAuthenticated={handleAuthenticated} />;
  }

  return (
    <div className="flex min-h-screen" style={{ backgroundColor: 'var(--bg-canvas)' }}>
      {/* Translucent Apple-Style Sidebar */}
      <aside className="glass-sidebar sticky top-0 hidden h-screen w-64 shrink-0 flex-col justify-between p-4 md:flex">
        <div className="space-y-6">
          {/* Brand */}
          <div className="flex items-center gap-3 px-2 pt-1">
            <div
              className="flex h-9 w-9 items-center justify-center rounded-xl font-bold text-sm shadow-sm"
              style={{
                backgroundColor: 'var(--accent-primary)',
                color: 'var(--text-on-accent)',
              }}
            >
              K
            </div>
            <div>
              <div className="text-base font-semibold leading-tight" style={{ color: 'var(--text-primary)' }}>
                {t('app.name')}
              </div>
              <div className="text-[11px]" style={{ color: 'var(--text-secondary)' }}>
                {t('app.tagline')}
              </div>
            </div>
          </div>

          {/* Nav items */}
          <nav className="space-y-1">
            {navItems.map((item) => {
              const active = activeTab === item.id;
              return (
                <button
                  key={item.id}
                  type="button"
                  onClick={() => setActiveTab(item.id)}
                  className="flex w-full items-center justify-between rounded-xl px-3 py-2.5 text-sm font-medium transition-all"
                  style={{
                    backgroundColor: active ? 'var(--bg-active)' : 'transparent',
                    color: active ? 'var(--accent-primary)' : 'var(--text-secondary)',
                  }}
                >
                  <span className="inline-flex items-center gap-2.5">
                    {item.icon}
                    <span>{item.label}</span>
                  </span>
                  {item.badge !== undefined && (
                    <span
                      className="rounded-full px-2 py-0.5 text-[11px] font-semibold"
                      style={{
                        backgroundColor:
                          item.badgeTone === 'danger'
                            ? 'var(--status-danger-soft)'
                            : item.badgeTone === 'warning'
                              ? 'var(--status-warning-soft)'
                              : 'var(--accent-primary)',
                        color:
                          item.badgeTone === 'danger'
                            ? 'var(--status-danger)'
                            : item.badgeTone === 'warning'
                              ? 'var(--status-warning)'
                              : 'var(--text-on-accent)',
                      }}
                    >
                      {item.badge}
                    </span>
                  )}
                </button>
              );
            })}
          </nav>
        </div>

        {/* Sidebar Footer: Connection & Safety Pill */}
        <div className="space-y-2.5">
          <div
            className="rounded-xl border p-3 text-xs"
            style={{
              backgroundColor: 'var(--bg-surface)',
              borderColor: 'var(--border-subtle)',
            }}
          >
            <div className="flex items-center gap-2">
              <span
                className="h-2 w-2 rounded-full"
                style={{
                  backgroundColor: health ? 'var(--status-success)' : 'var(--status-danger)',
                }}
              />
              <span className="font-medium" style={{ color: 'var(--text-primary)' }}>
                {health ? t('app.backendConnected') : t('app.backendOffline')}
              </span>
            </div>
            {health && (
              <div className="mt-1 text-[11px]" style={{ color: 'var(--text-secondary)' }}>
                v{health.version} · {t('app.cores', { count: health.cpu_cores })} ·{' '}
                {health.runtime_mode === 'docker' ? t('app.modeDocker') : t('app.modeDesktop')}
              </div>
            )}
          </div>

          <div
            className="flex items-center gap-1.5 px-2 text-[11px]"
            style={{ color: 'var(--text-tertiary)' }}
          >
            <ShieldCheck className="h-3.5 w-3.5 shrink-0" style={{ color: 'var(--status-success)' }} />
            <span>{t('app.zeroDeleteBadge')}</span>
          </div>

          {authEnabled && authenticated && (
            <button
              type="button"
              disabled={loggingOut}
              onClick={() => void handleLogout()}
              className="btn-ghost flex w-full items-center gap-2 rounded-xl px-3 py-2 text-xs font-medium"
              style={{ color: 'var(--text-secondary)' }}
            >
              <LogOut className="h-3.5 w-3.5 shrink-0" />
              <span>{t('auth.logout')}</span>
            </button>
          )}
        </div>
      </aside>

      {/* Main Column */}
      <div className="flex min-w-0 flex-1 flex-col">
        {/* Translucent Top Header */}
        <header className="glass-header sticky top-0 z-30 flex items-center justify-between gap-3 px-5 py-3">
          {/* Mobile Navigation Pills */}
          <div className="flex items-center gap-1.5 overflow-x-auto md:hidden">
            {navItems.map((item) => {
              const active = activeTab === item.id;
              return (
                <button
                  key={item.id}
                  type="button"
                  onClick={() => setActiveTab(item.id)}
                  className="inline-flex shrink-0 items-center gap-1.5 rounded-lg px-2.5 py-1.5 text-xs font-medium"
                  style={{
                    backgroundColor: active ? 'var(--bg-active)' : 'transparent',
                    color: active ? 'var(--accent-primary)' : 'var(--text-secondary)',
                  }}
                >
                  {item.icon}
                  <span>{item.label}</span>
                </button>
              );
            })}
          </div>

          {/* Desktop breadcrumb / safety badge */}
          <div className="hidden items-center gap-2 md:flex">
            <span className="text-sm font-semibold" style={{ color: 'var(--text-primary)' }}>
              {navItems.find((n) => n.id === activeTab)?.label}
            </span>
          </div>

          {/* Quick Activity Log, Theme & Language Controls */}
          <div className="flex shrink-0 items-center gap-2">
            <button
              type="button"
              onClick={() => {
                setLogJobFilter('');
                setActiveTab('logs');
              }}
              className="btn-secondary inline-flex items-center gap-1.5 px-2.5 py-1.5 text-xs font-medium"
              title={
                recentLogIssuesCount > 0
                  ? t('logs.recentIssuesTooltip', { count: recentLogIssuesCount })
                  : t('nav.activityLog')
              }
            >
              <ScrollText className="h-3.5 w-3.5" />
              <span className="hidden sm:inline">{t('nav.activityLog')}</span>
              {recentLogIssuesCount > 0 && (
                <span
                  className="rounded-full px-1.5 py-0.2 text-[10px] font-semibold"
                  style={{
                    backgroundColor:
                      logErrorCount > 0
                        ? 'var(--status-danger-soft)'
                        : 'var(--status-warning-soft)',
                    color:
                      logErrorCount > 0 ? 'var(--status-danger)' : 'var(--status-warning)',
                  }}
                >
                  {recentLogIssuesCount}
                </span>
              )}
            </button>

            <button
              type="button"
              onClick={() =>
                void handleUpdateSettings({ language: language === 'ro' ? 'en' : 'ro' })
              }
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

            {authEnabled && authenticated && (
              <button
                type="button"
                disabled={loggingOut}
                onClick={() => void handleLogout()}
                className="btn-secondary inline-flex items-center gap-1.5 px-2.5 py-1.5 text-xs font-medium"
                title={t('auth.logout')}
                aria-label={t('auth.logout')}
              >
                <LogOut className="h-3.5 w-3.5" />
                <span className="hidden lg:inline">{t('auth.logout')}</span>
              </button>
            )}
          </div>
        </header>

        {/* Active View Content */}
        <main className="mx-auto w-full max-w-6xl flex-1 px-5 py-7 sm:px-8">
          {activeTab === 'dashboard' && (
            <DashboardView
              jobs={jobs}
              batches={batches}
              defaultProfile={defaultProfile}
              cpuCores={health?.cpu_cores ?? 4}
              loading={loadingJobs}
              onCreateJob={handleCreateJob}
              onUpdateJob={handleUpdateJob}
              onDeleteJob={handleDeleteJob}
              onStartScan={handleStartScan}
              onOpenLive={handleOpenLive}
              onOpenReview={handleOpenReview}
              onOpenJobLog={handleOpenJobLog}
              onOpenHelp={handleOpenHelp}
            />
          )}

          {activeTab === 'live' && (
            <LiveScanView
              jobs={jobs}
              selectedJobId={selectedJobId}
              onSelectJob={setSelectedJobId}
              onRefreshJobs={handleRefreshJobsAndLogs}
              onOpenReview={handleOpenReview}
              onNotify={notify}
            />
          )}

          {activeTab === 'review' && (
            <ReviewView
              jobs={jobs}
              selectedJobId={selectedJobId}
              onSelectJob={setSelectedJobId}
              onQuarantineUpdated={handleRefreshBatchesAndLogs}
              onOpenHelp={handleOpenHelp}
              onNotify={notify}
            />
          )}

          {activeTab === 'quarantine' && (
            <QuarantineView
              batches={batches}
              onRefreshBatches={handleRefreshBatchesAndLogs}
              onOpenHelp={handleOpenHelp}
              onNotify={notify}
            />
          )}

          {activeTab === 'logs' && (
            <ActivityLogView
              jobs={jobs}
              initialJobId={logJobFilter}
              onLogsSummaryChanged={handleLogsSummaryChanged}
              onNotify={notify}
            />
          )}

          {activeTab === 'help' && (
            <HelpView
              focusedTopicId={focusedHelpTopic}
              onClearFocusedTopic={handleClearFocusedTopic}
            />
          )}

          {activeTab === 'settings' && (
            <SettingsView
              defaultProfile={defaultProfile}
              logRetentionDays={logRetentionDays}
              health={health}
              onUpdateSettings={handleUpdateSettings}
            />
          )}
        </main>
      </div>

      {/* Floating Toast Notification */}
      {toast && (
        <div
          role="status"
          className="surface-elevated fixed right-5 bottom-5 z-50 flex max-w-md items-center gap-3 px-4 py-3 text-sm"
          style={{
            borderColor:
              toast.tone === 'error'
                ? 'var(--status-danger)'
                : toast.tone === 'success'
                  ? 'var(--status-success)'
                  : 'var(--accent-primary)',
          }}
        >
          <span
            className="h-2 w-2 shrink-0 rounded-full"
            style={{
              backgroundColor:
                toast.tone === 'error'
                  ? 'var(--status-danger)'
                  : toast.tone === 'success'
                    ? 'var(--status-success)'
                    : 'var(--accent-primary)',
            }}
          />
          <span className="flex-1" style={{ color: 'var(--text-primary)' }}>
            {toast.text}
          </span>
          <button
            type="button"
            onClick={() => setToast(null)}
            className="btn-ghost p-1"
            aria-label={t('common.close')}
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      )}
    </div>
  );
};

export default App;

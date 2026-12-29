import React, { useCallback, useEffect, useMemo, useState } from 'react';
import {
  ArrowUp,
  ChevronRight,
  Folder,
  FolderCheck,
  HardDrive,
  Search,
  X,
} from 'lucide-react';
import { api } from '../api/client';
import type { BrowseResponse } from '../api/types';
import { useI18n } from '../i18n/I18nProvider';

interface FolderPickerModalProps {
  open: boolean;
  initialPath?: string;
  title?: string;
  onClose: () => void;
  onSelect: (path: string) => void;
}

interface BreadcrumbSegment {
  label: string;
  path: string;
}

function parseBreadcrumbs(currentPath: string | null): BreadcrumbSegment[] {
  if (!currentPath) return [];

  // Windows path (e.g. C:\ or C:\Projects\keepio)
  const winDriveMatch = currentPath.match(/^([A-Za-z]:)(?:[\\/](.*))?$/);
  if (winDriveMatch) {
    const driveRoot = `${winDriveMatch[1]}\\`;
    const rest = (winDriveMatch[2] ?? '').split(/[\\/]+/).filter(Boolean);
    const segments: BreadcrumbSegment[] = [{ label: driveRoot, path: driveRoot }];
    let acc = driveRoot;
    for (const part of rest) {
      acc = acc.endsWith('\\') ? `${acc}${part}` : `${acc}\\${part}`;
      segments.push({ label: part, path: acc });
    }
    return segments;
  }

  // POSIX path (e.g. / or /volume1/photos/2026)
  if (currentPath.startsWith('/')) {
    const parts = currentPath.split('/').filter(Boolean);
    const segments: BreadcrumbSegment[] = [{ label: '/', path: '/' }];
    let acc = '';
    for (const part of parts) {
      acc = `${acc}/${part}`;
      segments.push({ label: part, path: acc });
    }
    return segments;
  }

  return [{ label: currentPath, path: currentPath }];
}

export const FolderPickerModal: React.FC<FolderPickerModalProps> = ({
  open,
  initialPath,
  title,
  onClose,
  onSelect,
}) => {
  const { t } = useI18n();
  const [data, setData] = useState<BrowseResponse | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [filter, setFilter] = useState('');

  const loadDirectory = useCallback(async (targetPath?: string, fallbackToRoot = false) => {
    setLoading(true);
    setError(null);
    setFilter('');
    try {
      const res = await api.browseFs(targetPath);
      setData(res);
    } catch (err) {
      if (fallbackToRoot && targetPath) {
        try {
          const rootRes = await api.browseFs();
          setData(rootRes);
          return;
        } catch (rootErr) {
          setError(rootErr instanceof Error ? rootErr.message : String(rootErr));
          return;
        }
      }
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    if (!open) return;
    const trimmed = initialPath?.trim();
    void loadDirectory(trimmed || undefined, Boolean(trimmed));
  }, [open, initialPath, loadDirectory]);

  useEffect(() => {
    if (!open) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.stopPropagation();
        onClose();
      }
    };
    window.addEventListener('keydown', onKeyDown, true);
    return () => window.removeEventListener('keydown', onKeyDown, true);
  }, [open, onClose]);

  const breadcrumbs = useMemo(
    () => parseBreadcrumbs(data?.current_path ?? null),
    [data?.current_path],
  );

  const filteredEntries = useMemo(() => {
    const entries = data?.entries ?? [];
    const q = filter.trim().toLowerCase();
    if (!q) return entries;
    return entries.filter((entry) => entry.name.toLowerCase().includes(q));
  }, [data?.entries, filter]);

  if (!open) return null;

  const isAtRootList = data?.current_path === null;
  const isWindowsDriveRoot =
    typeof data?.current_path === 'string' && /^[A-Za-z]:\\?$/.test(data.current_path);
  const canGoUp = Boolean(data?.parent_path) || isWindowsDriveRoot;

  const handleGoUp = () => {
    if (data?.parent_path) {
      void loadDirectory(data.parent_path);
    } else if (isWindowsDriveRoot) {
      void loadDirectory(undefined);
    }
  };

  const handleSelectCurrent = () => {
    if (!data?.current_path) return;
    onSelect(data.current_path);
    onClose();
  };

  return (
    <div
      className="fixed inset-0 z-[60] flex items-center justify-center p-4"
      style={{ backgroundColor: 'var(--bg-overlay)', backdropFilter: 'blur(6px)' }}
      onClick={onClose}
    >
      <div
        className="surface-elevated flex max-h-[82vh] w-full max-w-2xl flex-col overflow-hidden"
        onClick={(e) => e.stopPropagation()}
      >
        {/* Header */}
        <div
          className="flex items-center justify-between px-5 py-4"
          style={{ borderBottom: '1px solid var(--border-subtle)' }}
        >
          <div>
            <h3 className="m-0 text-base font-semibold" style={{ color: 'var(--text-primary)' }}>
              {title ?? t('dashboard.folderPicker.title')}
            </h3>
            <p className="m-0 mt-0.5 text-xs" style={{ color: 'var(--text-secondary)' }}>
              {t('dashboard.folderPicker.subtitle')}
            </p>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="btn-ghost p-1.5"
            aria-label={t('common.close')}
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        {/* Navigation bar: Up button + Breadcrumbs */}
        <div
          className="flex flex-wrap items-center gap-2 px-5 py-3"
          style={{
            backgroundColor: 'var(--bg-canvas)',
            borderBottom: '1px solid var(--border-subtle)',
          }}
        >
          <button
            type="button"
            disabled={!canGoUp || loading}
            onClick={handleGoUp}
            className="btn-secondary inline-flex shrink-0 items-center gap-1.5 px-2.5 py-1.5 text-xs font-medium"
          >
            <ArrowUp className="h-3.5 w-3.5" />
            <span>{t('dashboard.folderPicker.up')}</span>
          </button>

          <nav
            aria-label="Breadcrumb"
            className="flex min-w-0 flex-1 flex-wrap items-center gap-1 rounded-xl border px-2.5 py-1.5 text-xs"
            style={{
              backgroundColor: 'var(--bg-surface)',
              borderColor: 'var(--border-subtle)',
            }}
          >
            <button
              type="button"
              onClick={() => void loadDirectory(undefined)}
              className="inline-flex items-center gap-1 rounded-md px-1.5 py-0.5 font-medium transition-colors"
              style={{
                color: isAtRootList ? 'var(--accent-primary)' : 'var(--text-secondary)',
                backgroundColor: isAtRootList ? 'var(--accent-primary-soft)' : 'transparent',
              }}
            >
              <HardDrive className="h-3.5 w-3.5" />
              <span>{t('dashboard.folderPicker.rootLabel')}</span>
            </button>

            {breadcrumbs.map((seg, idx) => {
              const isLast = idx === breadcrumbs.length - 1;
              return (
                <React.Fragment key={seg.path}>
                  <ChevronRight
                    className="h-3.5 w-3.5 shrink-0"
                    style={{ color: 'var(--text-tertiary)' }}
                  />
                  <button
                    type="button"
                    onClick={() => void loadDirectory(seg.path)}
                    className="max-w-[180px] truncate rounded-md px-1.5 py-0.5 font-mono transition-colors"
                    style={{
                      color: isLast ? 'var(--accent-primary)' : 'var(--text-primary)',
                      backgroundColor: isLast ? 'var(--accent-primary-soft)' : 'transparent',
                      fontWeight: isLast ? 600 : 400,
                    }}
                    title={seg.path}
                  >
                    {seg.label}
                  </button>
                </React.Fragment>
              );
            })}
          </nav>
        </div>

        {/* Filter bar */}
        <div
          className="px-5 py-2.5"
          style={{ borderBottom: '1px solid var(--border-subtle)' }}
        >
          <div className="relative">
            <Search
              className="pointer-events-none absolute top-1/2 left-3 h-3.5 w-3.5 -translate-y-1/2"
              style={{ color: 'var(--text-tertiary)' }}
            />
            <input
              type="text"
              value={filter}
              onChange={(e) => setFilter(e.target.value)}
              placeholder={t('dashboard.folderPicker.filterPlaceholder')}
              className="input-field w-full py-1.5 pr-3 pl-8 text-xs"
            />
          </div>
        </div>

        {/* Subfolders list */}
        <div className="min-h-[240px] flex-1 overflow-y-auto px-3 py-2">
          {error && (
            <div
              className="m-2 rounded-xl px-4 py-3 text-xs"
              style={{
                backgroundColor: 'var(--status-danger-soft)',
                color: 'var(--status-danger)',
              }}
            >
              {error}
            </div>
          )}

          {loading ? (
            <div
              className="flex h-48 items-center justify-center text-xs"
              style={{ color: 'var(--text-secondary)' }}
            >
              {t('common.loading')}
            </div>
          ) : filteredEntries.length === 0 ? (
            <div
              className="flex h-48 items-center justify-center text-center text-xs"
              style={{ color: 'var(--text-secondary)' }}
            >
              {filter.trim()
                ? t('dashboard.folderPicker.emptyFilter')
                : t('dashboard.folderPicker.emptyDir')}
            </div>
          ) : (
            <div className="space-y-0.5">
              {filteredEntries.map((entry) => (
                <button
                  key={entry.path}
                  type="button"
                  onClick={() => void loadDirectory(entry.path)}
                  className="flex w-full items-center justify-between gap-3 rounded-xl px-3 py-2.5 text-left transition-colors"
                  style={{ color: 'var(--text-primary)' }}
                  onMouseEnter={(e) => {
                    e.currentTarget.style.backgroundColor = 'var(--bg-hover)';
                  }}
                  onMouseLeave={(e) => {
                    e.currentTarget.style.backgroundColor = 'transparent';
                  }}
                >
                  <span className="flex min-w-0 items-center gap-2.5">
                    {isAtRootList ? (
                      <HardDrive
                        className="h-4 w-4 shrink-0"
                        style={{ color: 'var(--accent-primary)' }}
                      />
                    ) : (
                      <Folder
                        className="h-4 w-4 shrink-0"
                        style={{ color: 'var(--accent-primary)' }}
                      />
                    )}
                    <span className="truncate text-sm font-medium">{entry.name}</span>
                  </span>
                  <ChevronRight
                    className="h-4 w-4 shrink-0"
                    style={{ color: 'var(--text-tertiary)' }}
                  />
                </button>
              ))}
            </div>
          )}
        </div>

        {/* Footer: current selection + actions */}
        <div
          className="flex flex-col gap-3 px-5 py-4 sm:flex-row sm:items-center sm:justify-between"
          style={{
            backgroundColor: 'var(--bg-canvas)',
            borderTop: '1px solid var(--border-subtle)',
          }}
        >
          <div className="min-w-0 flex-1">
            <div
              className="text-[11px] font-medium uppercase tracking-wide"
              style={{ color: 'var(--text-tertiary)' }}
            >
              {t('dashboard.folderPicker.selectedPathLabel')}
            </div>
            <div
              className="mt-0.5 truncate font-mono text-xs"
              style={{
                color: data?.current_path ? 'var(--text-primary)' : 'var(--text-secondary)',
              }}
              title={data?.current_path ?? undefined}
            >
              {data?.current_path ?? t('dashboard.folderPicker.selectDriveHint')}
            </div>
          </div>

          <div className="flex shrink-0 items-center justify-end gap-2">
            <button
              type="button"
              onClick={onClose}
              className="btn-secondary px-3.5 py-2 text-xs font-medium"
            >
              {t('common.cancel')}
            </button>
            <button
              type="button"
              disabled={!data?.current_path || loading}
              onClick={handleSelectCurrent}
              className="btn-primary inline-flex items-center gap-1.5 px-4 py-2 text-xs font-medium"
            >
              <FolderCheck className="h-3.5 w-3.5" />
              <span>{t('dashboard.folderPicker.selectCurrent')}</span>
            </button>
          </div>
        </div>
      </div>
    </div>
  );
};

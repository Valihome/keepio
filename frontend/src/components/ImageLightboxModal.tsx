import React, { useEffect, useState } from 'react';
import { ImageOff, Shield, X } from 'lucide-react';
import { api } from '../api/client';
import type { DuplicateItemView } from '../api/types';
import { useI18n } from '../i18n/I18nProvider';
import { formatBytes, getFileName } from '../utils/format';

interface ImageLightboxModalProps {
  item: DuplicateItemView | null;
  onClose: () => void;
}

export const ImageLightboxModal: React.FC<ImageLightboxModalProps> = ({ item, onClose }) => {
  const { t } = useI18n();
  const [loadState, setLoadState] = useState<'loading' | 'loaded' | 'error'>('loading');

  useEffect(() => {
    if (!item) return;
    setLoadState('loading');
  }, [item]);

  useEffect(() => {
    if (!item) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        event.stopPropagation();
        onClose();
      }
    };
    window.addEventListener('keydown', onKeyDown, true);
    return () => window.removeEventListener('keydown', onKeyDown, true);
  }, [item, onClose]);

  if (!item) return null;

  const fileName = getFileName(item.path);
  const previewUrl = api.getFileThumbnailUrl(item.file_id, 'preview');
  const isKept = item.is_read_only || item.recommendation === 'KEEP';

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label={fileName}
      className="fixed inset-0 z-50 flex items-center justify-center p-4 sm:p-6"
      style={{ backgroundColor: 'var(--bg-overlay)', backdropFilter: 'blur(10px)' }}
      onClick={onClose}
    >
      <div
        className="surface-elevated flex max-h-[90vh] w-full max-w-4xl flex-col overflow-hidden"
        onClick={(e) => e.stopPropagation()}
      >
        {/* Top bar */}
        <div
          className="flex items-center justify-between gap-3 px-5 py-3"
          style={{ borderBottom: '1px solid var(--border-subtle)' }}
        >
          <span
            className="truncate text-sm font-semibold"
            style={{ color: 'var(--text-primary)' }}
          >
            {fileName}
          </span>
          <div className="flex shrink-0 items-center gap-2">
            <span
              className="hidden text-[11px] sm:inline"
              style={{ color: 'var(--text-tertiary)' }}
            >
              {t('review.lightbox.escHint')}
            </span>
            <button
              type="button"
              onClick={onClose}
              className="btn-ghost p-1.5"
              aria-label={t('common.close')}
            >
              <X className="h-4 w-4" />
            </button>
          </div>
        </div>

        {/* Image preview stage */}
        <div
          className="relative flex min-h-[260px] flex-1 items-center justify-center overflow-hidden p-4 sm:p-6"
          style={{ backgroundColor: 'var(--bg-canvas)' }}
        >
          {loadState === 'loading' && (
            <div
              className="flex flex-col items-center gap-3"
              style={{ color: 'var(--text-secondary)' }}
            >
              <div
                className="h-48 w-64 animate-pulse rounded-xl"
                style={{ backgroundColor: 'var(--bg-subtle)' }}
              />
              <span className="text-xs">{t('review.lightbox.loading')}</span>
            </div>
          )}

          {loadState === 'error' ? (
            <div
              className="flex flex-col items-center gap-2 py-12 text-center"
              style={{ color: 'var(--text-secondary)' }}
            >
              <ImageOff className="h-9 w-9" style={{ color: 'var(--text-tertiary)' }} />
              <p className="m-0 text-sm">{t('review.lightbox.unavailable')}</p>
            </div>
          ) : (
            <img
              src={previewUrl}
              alt={fileName}
              onLoad={() => setLoadState('loaded')}
              onError={() => setLoadState('error')}
              className={`max-h-[64vh] max-w-full rounded-xl object-contain transition-opacity duration-200 ${
                loadState === 'loaded' ? 'opacity-100' : 'absolute opacity-0'
              }`}
              style={{ boxShadow: 'var(--shadow-md)' }}
            />
          )}
        </div>

        {/* Discrete file metadata footer */}
        <div
          className="space-y-2 px-5 py-3.5"
          style={{
            backgroundColor: 'var(--bg-surface)',
            borderTop: '1px solid var(--border-subtle)',
          }}
        >
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex min-w-0 flex-wrap items-center gap-2">
              <span
                className="truncate text-sm font-medium"
                style={{ color: 'var(--text-primary)' }}
              >
                {fileName}
              </span>
              <span
                className="rounded-md px-2 py-0.5 text-xs font-medium"
                style={{
                  backgroundColor: 'var(--bg-subtle)',
                  color: 'var(--text-secondary)',
                }}
              >
                {formatBytes(item.size)}
              </span>
            </div>

            <span
              className="inline-flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-xs font-medium"
              style={{
                backgroundColor: isKept
                  ? 'var(--status-success-soft)'
                  : 'var(--status-warning-soft)',
                color: isKept ? 'var(--status-success)' : 'var(--status-warning)',
              }}
            >
              {item.is_read_only && <Shield className="h-3.5 w-3.5" />}
              {isKept
                ? t('review.lightbox.statusKeep')
                : t('review.lightbox.statusQuarantine')}
            </span>
          </div>

          <div
            className="break-all font-mono text-xs"
            style={{ color: 'var(--text-secondary)' }}
            title={item.path}
          >
            {item.path}
          </div>
        </div>
      </div>
    </div>
  );
};

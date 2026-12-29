import React, { useEffect, useState } from 'react';
import {
  File,
  FileArchive,
  FileCode2,
  FileText,
  Film,
  Image as ImageIcon,
  Music,
  ZoomIn,
} from 'lucide-react';
import { api } from '../api/client';
import { useI18n } from '../i18n/I18nProvider';
import { getFileName } from '../utils/format';

const IMAGE_EXTENSIONS = new Set(['jpg', 'jpeg', 'png', 'webp', 'gif', 'bmp']);
const VIDEO_EXTENSIONS = new Set([
  'mp4',
  'mov',
  'mkv',
  'avi',
  'webm',
  'm4v',
  'wmv',
  'flv',
  'ts',
  '3gp',
]);
const AUDIO_EXTENSIONS = new Set(['mp3', 'flac', 'wav', 'aac', 'ogg', 'm4a', 'opus', 'wma']);
const DOC_EXTENSIONS = new Set([
  'pdf',
  'doc',
  'docx',
  'xls',
  'xlsx',
  'ppt',
  'pptx',
  'txt',
  'md',
  'csv',
  'rtf',
  'odt',
  'ods',
  'odp',
]);
const ARCHIVE_EXTENSIONS = new Set([
  'zip',
  'rar',
  '7z',
  'tar',
  'gz',
  'bz2',
  'xz',
  'tgz',
  'iso',
  'dmg',
]);
const CODE_EXTENSIONS = new Set([
  'json',
  'xml',
  'yaml',
  'yml',
  'toml',
  'js',
  'ts',
  'tsx',
  'jsx',
  'rs',
  'py',
  'go',
  'java',
  'c',
  'cpp',
  'h',
  'html',
  'css',
  'sql',
  'sh',
]);

export function getFileExtension(filePath: string): string {
  const fileName = getFileName(filePath);
  const dotIdx = fileName.lastIndexOf('.');
  if (dotIdx <= 0 || dotIdx === fileName.length - 1) return '';
  return fileName.slice(dotIdx + 1).toLowerCase();
}

export function isPreviewableImagePath(filePath: string): boolean {
  return IMAGE_EXTENSIONS.has(getFileExtension(filePath));
}

interface FileThumbnailProps {
  fileId: number;
  filePath: string;
  onPreview?: () => void;
}

export const FileThumbnail: React.FC<FileThumbnailProps> = ({
  fileId,
  filePath,
  onPreview,
}) => {
  const { t } = useI18n();
  const ext = getFileExtension(filePath);
  const isImage = IMAGE_EXTENSIONS.has(ext);
  const fileName = getFileName(filePath);

  const [loadState, setLoadState] = useState<'loading' | 'loaded' | 'error'>(
    isImage ? 'loading' : 'error',
  );

  useEffect(() => {
    setLoadState(isImage ? 'loading' : 'error');
  }, [fileId, isImage]);

  if (isImage && loadState !== 'error') {
    const thumbUrl = api.getFileThumbnailUrl(fileId, 'thumb');

    return (
      <button
        type="button"
        onClick={(e) => {
          e.stopPropagation();
          onPreview?.();
        }}
        aria-label={t('review.lightbox.openPreview', { name: fileName })}
        title={t('review.lightbox.openPreview', { name: fileName })}
        className="group relative h-14 w-14 shrink-0 overflow-hidden rounded-xl border transition-all focus-visible:outline-2"
        style={{
          backgroundColor: 'var(--bg-subtle)',
          borderColor: 'var(--border-subtle)',
        }}
      >
        {loadState === 'loading' && (
          <div
            aria-hidden="true"
            className="absolute inset-0 animate-pulse"
            style={{ backgroundColor: 'var(--bg-subtle)' }}
          />
        )}

        <img
          src={thumbUrl}
          alt={fileName}
          loading="lazy"
          decoding="async"
          onLoad={() => setLoadState('loaded')}
          onError={() => setLoadState('error')}
          className={`h-full w-full object-cover transition-all duration-200 group-hover:scale-105 ${
            loadState === 'loaded' ? 'opacity-100' : 'opacity-0'
          }`}
        />

        {loadState === 'loaded' && (
          <span
            aria-hidden="true"
            className="pointer-events-none absolute inset-0 flex items-center justify-center opacity-0 transition-opacity duration-150 group-hover:opacity-100"
            style={{ backgroundColor: 'var(--bg-overlay)' }}
          >
            <ZoomIn className="h-4 w-4" style={{ color: 'var(--text-on-accent)' }} />
          </span>
        )}
      </button>
    );
  }

  const IconComponent = VIDEO_EXTENSIONS.has(ext)
    ? Film
    : AUDIO_EXTENSIONS.has(ext)
      ? Music
      : DOC_EXTENSIONS.has(ext)
        ? FileText
        : ARCHIVE_EXTENSIONS.has(ext)
          ? FileArchive
          : CODE_EXTENSIONS.has(ext)
            ? FileCode2
            : isImage
              ? ImageIcon
              : File;

  const badgeExt = ext && ext.length <= 4 ? ext.toUpperCase() : null;

  return (
    <div
      aria-hidden="true"
      className="flex h-14 w-14 shrink-0 flex-col items-center justify-center gap-0.5 rounded-xl border"
      style={{
        backgroundColor: 'var(--bg-subtle)',
        borderColor: 'var(--border-subtle)',
        color: 'var(--text-secondary)',
      }}
    >
      <IconComponent className="h-5 w-5" strokeWidth={1.75} />
      {badgeExt && (
        <span
          className="text-[9px] font-semibold tracking-wider"
          style={{ color: 'var(--text-tertiary)' }}
        >
          {badgeExt}
        </span>
      )}
    </div>
  );
};

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 B';
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  let val = bytes;
  let unitIdx = 0;
  while (val >= 1024 && unitIdx < units.length - 1) {
    val /= 1024;
    unitIdx += 1;
  }
  const decimals = unitIdx <= 1 ? 0 : val >= 100 ? 1 : 2;
  return `${val.toFixed(decimals)} ${units[unitIdx]}`;
}

export function formatTimestamp(unixSecs: number | null | undefined, locale: 'ro' | 'en'): string {
  if (!unixSecs) return '—';
  const date = new Date(unixSecs * 1000);
  return new Intl.DateTimeFormat(locale === 'ro' ? 'ro-RO' : 'en-US', {
    dateStyle: 'medium',
    timeStyle: 'short',
  }).format(date);
}

export function getFileName(fullPath: string): string {
  const normalized = fullPath.replace(/\\/g, '/');
  const idx = normalized.lastIndexOf('/');
  return idx >= 0 ? normalized.slice(idx + 1) : normalized;
}

export function getDirName(fullPath: string): string {
  const normalized = fullPath.replace(/\\/g, '/');
  const idx = normalized.lastIndexOf('/');
  return idx > 0 ? normalized.slice(0, idx) : '';
}

export function shortId(id: string): string {
  return id.length > 10 ? id.slice(0, 8) : id;
}

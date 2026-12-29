import React, { useEffect, useRef, useState } from 'react';
import { AlertCircle, FolderOpen, FolderPlus, Shield, Trash2, X } from 'lucide-react';
import type { CreateJobInput, Job, JobFolderInput, ThrottleProfile } from '../api/types';
import { useI18n } from '../i18n/I18nProvider';
import { FolderPickerModal } from './FolderPickerModal';
import { HelpTooltip } from './HelpTooltip';
import { ImpactEstimator } from './ImpactEstimator';

interface JobModalProps {
  open: boolean;
  editingJob: Job | null;
  defaultProfile: ThrottleProfile;
  cpuCores: number;
  submitting: boolean;
  onClose: () => void;
  onSubmit: (payload: CreateJobInput, editingJobId?: string) => Promise<void>;
  onOpenHelp: (topicId?: string) => void;
}

interface FolderDraft {
  key: string;
  path: string;
  priority: number;
  is_read_only: boolean;
}

interface FormFieldErrors {
  name?: string;
  quarantineDir?: string;
  folders: Record<string, string>;
  foldersGeneral?: string;
}

const EMPTY_FIELD_ERRORS: FormFieldErrors = { folders: {} };

function makeFolderDraft(idx: number): FolderDraft {
  return {
    key: `${Date.now()}-${Math.random().toString(36).slice(2)}`,
    path: '',
    priority: (idx + 1) * 10,
    is_read_only: idx === 0,
  };
}

export const JobModal: React.FC<JobModalProps> = ({
  open,
  editingJob,
  defaultProfile,
  cpuCores,
  submitting,
  onClose,
  onSubmit,
  onOpenHelp,
}) => {
  const { t } = useI18n();
  const [name, setName] = useState('');
  const [quarantineDir, setQuarantineDir] = useState('');
  const [profile, setProfile] = useState<ThrottleProfile>(defaultProfile);
  const [folders, setFolders] = useState<FolderDraft[]>([makeFolderDraft(0), makeFolderDraft(1)]);
  const [error, setError] = useState<string | null>(null);
  const [fieldErrors, setFieldErrors] = useState<FormFieldErrors>(EMPTY_FIELD_ERRORS);
  const [pickerTarget, setPickerTarget] = useState<
    | { kind: 'quarantine'; initialPath: string }
    | { kind: 'folder'; key: string; initialPath: string }
    | null
  >(null);

  const nameInputRef = useRef<HTMLInputElement>(null);
  const quarantineInputRef = useRef<HTMLInputElement>(null);
  const folderInputRefs = useRef<Map<string, HTMLInputElement>>(new Map());
  const errorBannerRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    setError(null);
    setFieldErrors(EMPTY_FIELD_ERRORS);
    if (editingJob) {
      setName(editingJob.name);
      setQuarantineDir(editingJob.quarantine_dir);
      setProfile(editingJob.throttle_profile);
      setFolders(
        editingJob.folders.length > 0
          ? editingJob.folders.map((f) => ({
              key: `existing-${f.id}`,
              path: f.path,
              priority: f.priority,
              is_read_only: f.is_read_only,
            }))
          : [makeFolderDraft(0)],
      );
    } else {
      setName('');
      setQuarantineDir('');
      setProfile(defaultProfile);
      setFolders([makeFolderDraft(0), makeFolderDraft(1)]);
    }
  }, [open, editingJob, defaultProfile]);

  useEffect(() => {
    if (!open) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && !submitting && !pickerTarget) onClose();
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [open, submitting, pickerTarget, onClose]);

  if (!open) return null;

  const folderInputsForEstimator: JobFolderInput[] = folders.map((f) => ({
    path: f.path,
    priority: f.priority,
    is_read_only: f.is_read_only,
  }));

  const handleAddFolder = () => {
    setFolders((prev) => [...prev, makeFolderDraft(prev.length)]);
  };

  const handleRemoveFolder = (key: string) => {
    setFolders((prev) => (prev.length > 1 ? prev.filter((f) => f.key !== key) : prev));
    setFieldErrors((prev) => {
      if (!prev.folders[key]) return prev;
      const nextFolders = { ...prev.folders };
      delete nextFolders[key];
      return { ...prev, folders: nextFolders };
    });
  };

  const handleUpdateFolder = (key: string, patch: Partial<FolderDraft>) => {
    setFolders((prev) => prev.map((f) => (f.key === key ? { ...f, ...patch } : f)));
    if (patch.path !== undefined) {
      setFieldErrors((prev) => {
        if (!prev.folders[key] && !prev.foldersGeneral) return prev;
        const nextFolders = { ...prev.folders };
        delete nextFolders[key];
        return { ...prev, folders: nextFolders, foldersGeneral: undefined };
      });
    }
  };

  const focusAndScroll = (el: HTMLElement | null) => {
    if (!el) return;
    el.scrollIntoView({ behavior: 'smooth', block: 'center' });
    if ('focus' in el && typeof (el as HTMLInputElement).focus === 'function') {
      window.setTimeout(() => (el as HTMLInputElement).focus({ preventScroll: true }), 180);
    }
  };

  const handleSubmit = async (event: React.FormEvent) => {
    event.preventDefault();
    setError(null);

    const nextErrors: FormFieldErrors = { folders: {} };
    let firstInvalidEl: HTMLElement | null = null;

    if (!name.trim()) {
      nextErrors.name = t('dashboard.form.validationName');
      firstInvalidEl = firstInvalidEl ?? nameInputRef.current;
    }

    if (!quarantineDir.trim()) {
      nextErrors.quarantineDir = t('dashboard.form.validationQuarantine');
      firstInvalidEl = firstInvalidEl ?? quarantineInputRef.current;
    }

    const nonEmptyDrafts = folders.filter((f) => f.path.trim().length > 0);
    if (nonEmptyDrafts.length === 0) {
      nextErrors.foldersGeneral = t('dashboard.form.validationFolders');
      const firstFolder = folders[0];
      if (firstFolder) {
        nextErrors.folders[firstFolder.key] = t('dashboard.form.validationFolderEmpty');
        firstInvalidEl = firstInvalidEl ?? folderInputRefs.current.get(firstFolder.key) ?? null;
      }
    } else {
      const seen = new Set<string>();
      for (const draft of nonEmptyDrafts) {
        const trimmed = draft.path.trim();
        if (seen.has(trimmed)) {
          nextErrors.folders[draft.key] = t('dashboard.form.validationDuplicateFolder');
          firstInvalidEl = firstInvalidEl ?? folderInputRefs.current.get(draft.key) ?? null;
        } else {
          seen.add(trimmed);
        }
      }
    }

    const hasValidationErrors =
      Boolean(nextErrors.name) ||
      Boolean(nextErrors.quarantineDir) ||
      Boolean(nextErrors.foldersGeneral) ||
      Object.keys(nextErrors.folders).length > 0;

    if (hasValidationErrors) {
      setFieldErrors(nextErrors);
      setError(t('dashboard.form.validationSummary'));
      focusAndScroll(firstInvalidEl ?? errorBannerRef.current);
      return;
    }

    setFieldErrors(EMPTY_FIELD_ERRORS);

    const cleanedFolders: JobFolderInput[] = nonEmptyDrafts.map((f) => ({
      path: f.path.trim(),
      priority: Number.isFinite(f.priority) ? Math.max(1, Math.round(f.priority)) : 10,
      is_read_only: f.is_read_only,
    }));

    try {
      await onSubmit(
        {
          name: name.trim(),
          quarantine_dir: quarantineDir.trim(),
          throttle_profile: profile,
          scan_mode: 'exact',
          folders: cleanedFolders,
        },
        editingJob?.id,
      );
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
      focusAndScroll(errorBannerRef.current);
    }
  };

  const profileOptions: ThrottleProfile[] = ['silent', 'balanced', 'turbo'];

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center p-4"
      style={{ backgroundColor: 'var(--bg-overlay)', backdropFilter: 'blur(6px)' }}
      onClick={() => !submitting && onClose()}
    >
      <div
        className="surface-elevated flex max-h-[90vh] w-full max-w-3xl flex-col overflow-hidden"
        onClick={(e) => e.stopPropagation()}
      >
        <div
          className="flex items-center justify-between px-6 py-4"
          style={{ borderBottom: '1px solid var(--border-subtle)' }}
        >
          <h3 className="m-0 text-lg font-semibold" style={{ color: 'var(--text-primary)' }}>
            {editingJob ? t('dashboard.form.editTitle') : t('dashboard.form.createTitle')}
          </h3>
          <button
            type="button"
            onClick={onClose}
            disabled={submitting}
            className="btn-ghost p-1.5"
            aria-label={t('common.close')}
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <form onSubmit={handleSubmit} noValidate className="flex-1 space-y-5 overflow-y-auto px-6 py-5">
          {error && (
            <div
              ref={errorBannerRef}
              role="alert"
              className="flex items-center gap-2 rounded-xl border px-4 py-3 text-sm font-medium"
              style={{
                backgroundColor: 'var(--status-danger-soft)',
                borderColor: 'var(--status-danger)',
                color: 'var(--status-danger)',
              }}
            >
              <AlertCircle className="h-4 w-4 shrink-0" />
              <span>{error}</span>
            </div>
          )}

          {/* Name & Quarantine Directory */}
          <div className="grid gap-4 sm:grid-cols-2">
            <div>
              <label
                className="mb-1.5 block text-xs font-medium"
                style={{
                  color: fieldErrors.name ? 'var(--status-danger)' : 'var(--text-secondary)',
                }}
              >
                {t('dashboard.form.nameLabel')} *
              </label>
              <input
                ref={nameInputRef}
                type="text"
                value={name}
                onChange={(e) => {
                  setName(e.target.value);
                  if (fieldErrors.name) {
                    setFieldErrors((prev) => ({ ...prev, name: undefined }));
                  }
                }}
                placeholder={t('dashboard.form.namePlaceholder')}
                aria-invalid={Boolean(fieldErrors.name)}
                className="input-field w-full px-3.5 py-2 text-sm"
                style={
                  fieldErrors.name
                    ? {
                        borderColor: 'var(--status-danger)',
                        boxShadow: '0 0 0 3px var(--status-danger-soft)',
                      }
                    : undefined
                }
                autoFocus
              />
              {fieldErrors.name && (
                <p
                  className="m-0 mt-1.5 flex items-center gap-1 text-xs font-medium"
                  style={{ color: 'var(--status-danger)' }}
                >
                  <AlertCircle className="h-3.5 w-3.5 shrink-0" />
                  <span>{fieldErrors.name}</span>
                </p>
              )}
            </div>

            <div>
              <label
                className="mb-1.5 flex items-center gap-1.5 text-xs font-medium"
                style={{
                  color: fieldErrors.quarantineDir
                    ? 'var(--status-danger)'
                    : 'var(--text-secondary)',
                }}
              >
                <span>{t('dashboard.form.quarantineLabel')} *</span>
                <HelpTooltip
                  text={t('tooltips.quarantineDir')}
                  helpTopicId="quarantine-dir"
                  onOpenHelp={onOpenHelp}
                />
              </label>
              <div className="flex items-center gap-2">
                <input
                  ref={quarantineInputRef}
                  type="text"
                  value={quarantineDir}
                  onChange={(e) => {
                    setQuarantineDir(e.target.value);
                    if (fieldErrors.quarantineDir) {
                      setFieldErrors((prev) => ({ ...prev, quarantineDir: undefined }));
                    }
                  }}
                  placeholder={t('dashboard.form.quarantinePlaceholder')}
                  aria-invalid={Boolean(fieldErrors.quarantineDir)}
                  className="input-field min-w-0 flex-1 px-3.5 py-2 font-mono text-xs"
                  style={
                    fieldErrors.quarantineDir
                      ? {
                          borderColor: 'var(--status-danger)',
                          boxShadow: '0 0 0 3px var(--status-danger-soft)',
                        }
                      : undefined
                  }
                />
                <button
                  type="button"
                  onClick={() =>
                    setPickerTarget({ kind: 'quarantine', initialPath: quarantineDir })
                  }
                  className="btn-secondary inline-flex shrink-0 items-center gap-1.5 px-3 py-2 text-xs font-medium"
                >
                  <FolderOpen className="h-3.5 w-3.5" />
                  <span>{t('dashboard.form.browse')}</span>
                </button>
              </div>
              {fieldErrors.quarantineDir && (
                <p
                  className="m-0 mt-1.5 flex items-center gap-1 text-xs font-medium"
                  style={{ color: 'var(--status-danger)' }}
                >
                  <AlertCircle className="h-3.5 w-3.5 shrink-0" />
                  <span>{fieldErrors.quarantineDir}</span>
                </p>
              )}
            </div>
          </div>

          {/* Throttle Profile Selector */}
          <div>
            <label
              className="mb-2 flex items-center gap-1.5 text-xs font-medium"
              style={{ color: 'var(--text-secondary)' }}
            >
              <span>{t('dashboard.form.profileLabel')}</span>
              <HelpTooltip
                text={t('tooltips.throttleProfile')}
                helpTopicId="profile-silent"
                onOpenHelp={onOpenHelp}
              />
            </label>
            <div className="grid gap-2.5 sm:grid-cols-3">
              {profileOptions.map((opt) => {
                const active = profile === opt;
                return (
                  <button
                    key={opt}
                    type="button"
                    onClick={() => setProfile(opt)}
                    className="rounded-xl border p-3 text-left transition-all"
                    style={{
                      backgroundColor: active ? 'var(--accent-primary-soft)' : 'var(--bg-surface)',
                      borderColor: active ? 'var(--accent-primary)' : 'var(--border-subtle)',
                    }}
                  >
                    <div
                      className="text-sm font-semibold"
                      style={{
                        color: active ? 'var(--accent-primary)' : 'var(--text-primary)',
                      }}
                    >
                      {t(`profiles.${opt}`)}
                    </div>
                    <div className="mt-1 text-xs leading-snug" style={{ color: 'var(--text-secondary)' }}>
                      {t(`profiles.${opt}Desc`)}
                    </div>
                  </button>
                );
              })}
            </div>
          </div>

          {/* Folders List */}
          <div>
            <div className="mb-2 flex items-center justify-between">
              <div className="flex items-center gap-2">
                <span className="text-xs font-medium" style={{ color: 'var(--text-secondary)' }}>
                  {t('dashboard.form.foldersLabel')}
                </span>
                <HelpTooltip
                  text={t('tooltips.readOnly')}
                  helpTopicId="read-only"
                  onOpenHelp={onOpenHelp}
                />
                <HelpTooltip
                  text={t('tooltips.priority')}
                  helpTopicId="priority"
                  onOpenHelp={onOpenHelp}
                />
              </div>
              <button
                type="button"
                onClick={handleAddFolder}
                className="btn-secondary inline-flex items-center gap-1.5 px-2.5 py-1 text-xs font-medium"
              >
                <FolderPlus className="h-3.5 w-3.5" />
                {t('dashboard.form.addFolder')}
              </button>
            </div>

            <div className="space-y-2.5">
              {folders.map((folder, index) => {
                const folderErr = fieldErrors.folders[folder.key];
                return (
                <div
                  key={folder.key}
                  className="flex flex-col gap-2 rounded-xl border p-3"
                  style={{
                    backgroundColor: 'var(--bg-surface)',
                    borderColor: folderErr
                      ? 'var(--status-danger)'
                      : folder.is_read_only
                        ? 'var(--status-success)'
                        : 'var(--border-subtle)',
                  }}
                >
                  <div className="flex flex-col gap-2.5 sm:flex-row sm:items-center">
                    <div className="flex min-w-0 flex-1 items-center gap-2">
                      <input
                        ref={(el) => {
                          if (el) folderInputRefs.current.set(folder.key, el);
                          else folderInputRefs.current.delete(folder.key);
                        }}
                        type="text"
                        value={folder.path}
                        onChange={(e) => handleUpdateFolder(folder.key, { path: e.target.value })}
                        placeholder={t('dashboard.form.folderPathPlaceholder')}
                        aria-invalid={Boolean(folderErr)}
                        className="input-field min-w-0 flex-1 px-3 py-1.5 font-mono text-xs"
                        style={
                          folderErr
                            ? {
                                borderColor: 'var(--status-danger)',
                                boxShadow: '0 0 0 3px var(--status-danger-soft)',
                              }
                            : undefined
                        }
                      />
                      <button
                        type="button"
                        onClick={() =>
                          setPickerTarget({
                            kind: 'folder',
                            key: folder.key,
                            initialPath: folder.path,
                          })
                        }
                        className="btn-secondary inline-flex shrink-0 items-center gap-1.5 px-2.5 py-1.5 text-xs font-medium"
                      >
                        <FolderOpen className="h-3.5 w-3.5" />
                        <span>{t('dashboard.form.browse')}</span>
                      </button>
                    </div>

                    <div className="flex flex-wrap items-center gap-2.5">
                      <label
                        className="inline-flex items-center gap-1.5 text-xs"
                        style={{ color: 'var(--text-secondary)' }}
                      >
                        <span>{t('dashboard.form.priorityLabel')}</span>
                        <input
                          type="number"
                          min={1}
                          max={999}
                          value={folder.priority}
                          onChange={(e) =>
                            handleUpdateFolder(folder.key, {
                              priority: Number(e.target.value) || (index + 1) * 10,
                            })
                          }
                          className="input-field w-16 px-2 py-1 text-center text-xs"
                        />
                      </label>

                      <label
                        className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg border px-2.5 py-1.5 text-xs font-medium select-none"
                        style={{
                          backgroundColor: folder.is_read_only
                            ? 'var(--status-success-soft)'
                            : 'var(--bg-subtle)',
                          borderColor: folder.is_read_only
                            ? 'var(--status-success)'
                            : 'transparent',
                          color: folder.is_read_only
                            ? 'var(--status-success)'
                            : 'var(--text-secondary)',
                        }}
                      >
                        <input
                          type="checkbox"
                          checked={folder.is_read_only}
                          onChange={(e) =>
                            handleUpdateFolder(folder.key, { is_read_only: e.target.checked })
                          }
                          className="sr-only"
                        />
                        <Shield className="h-3.5 w-3.5" />
                        <span>{t('dashboard.form.readOnlyShort')}</span>
                      </label>

                      <button
                        type="button"
                        onClick={() => handleRemoveFolder(folder.key)}
                        disabled={folders.length <= 1}
                        className="btn-ghost p-1.5 disabled:opacity-30"
                        aria-label={t('dashboard.form.removeFolder')}
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                      </button>
                    </div>
                  </div>
                  {folderErr && (
                    <p
                      className="m-0 flex items-center gap-1 text-xs font-medium"
                      style={{ color: 'var(--status-danger)' }}
                    >
                      <AlertCircle className="h-3.5 w-3.5 shrink-0" />
                      <span>{folderErr}</span>
                    </p>
                  )}
                </div>
                );
              })}
            </div>
          </div>

          {/* Live Impact Estimator */}
          <ImpactEstimator profile={profile} folders={folderInputsForEstimator} cpuCores={cpuCores} />

          {/* Actions */}
          <div
            className="flex items-center justify-end gap-2.5 pt-3"
            style={{ borderTop: '1px solid var(--border-subtle)' }}
          >
            <button
              type="button"
              onClick={onClose}
              disabled={submitting}
              className="btn-secondary px-4 py-2 text-sm font-medium"
            >
              {t('common.cancel')}
            </button>
            <button
              type="submit"
              disabled={submitting}
              className="btn-primary px-5 py-2 text-sm font-medium"
            >
              {editingJob ? t('dashboard.form.saveChanges') : t('dashboard.form.createJob')}
            </button>
          </div>
        </form>
      </div>

      <FolderPickerModal
        open={pickerTarget !== null}
        initialPath={pickerTarget?.initialPath}
        title={
          pickerTarget?.kind === 'quarantine'
            ? t('dashboard.form.quarantineLabel')
            : t('dashboard.folderPicker.title')
        }
        onClose={() => setPickerTarget(null)}
        onSelect={(selectedPath) => {
          if (!pickerTarget) return;
          if (pickerTarget.kind === 'quarantine') {
            setQuarantineDir(selectedPath);
            if (fieldErrors.quarantineDir) {
              setFieldErrors((prev) => ({ ...prev, quarantineDir: undefined }));
            }
          } else {
            handleUpdateFolder(pickerTarget.key, { path: selectedPath });
          }
        }}
      />
    </div>
  );
};

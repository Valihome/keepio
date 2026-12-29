import React, { useEffect, useMemo, useRef, useState } from 'react';
import { BookOpen, Compass, GitCompare, Search, ShieldCheck, X } from 'lucide-react';
import { useI18n } from '../i18n/I18nProvider';

type HelpTab = 'all' | 'quickstart' | 'dictionary' | 'matrix';

interface HelpViewProps {
  focusedTopicId?: string | null;
  onClearFocusedTopic?: () => void;
}

export const HelpView: React.FC<HelpViewProps> = ({
  focusedTopicId,
  onClearFocusedTopic,
}) => {
  const { t, helpData } = useI18n();
  const [query, setQuery] = useState('');
  const [tab, setTab] = useState<HelpTab>('all');
  const topicRefs = useRef<Map<string, HTMLElement>>(new Map());

  useEffect(() => {
    if (!focusedTopicId) return;
    setTab('all');
    setQuery('');
    const timer = window.setTimeout(() => {
      const el = topicRefs.current.get(focusedTopicId);
      if (el) {
        el.scrollIntoView({ behavior: 'smooth', block: 'center' });
      }
    }, 80);
    return () => window.clearTimeout(timer);
  }, [focusedTopicId]);

  const normalizedQuery = query.trim().toLowerCase();

  const filteredQuickstart = useMemo(() => {
    if (!normalizedQuery) return helpData.quickstartSteps;
    return helpData.quickstartSteps.filter(
      (s) =>
        s.title.toLowerCase().includes(normalizedQuery) ||
        s.body.toLowerCase().includes(normalizedQuery),
    );
  }, [helpData.quickstartSteps, normalizedQuery]);

  const filteredDictionary = useMemo(() => {
    if (!normalizedQuery) return helpData.dictionary;
    return helpData.dictionary.filter(
      (item) =>
        item.title.toLowerCase().includes(normalizedQuery) ||
        item.category.toLowerCase().includes(normalizedQuery) ||
        item.summary.toLowerCase().includes(normalizedQuery) ||
        item.whenToUse.toLowerCase().includes(normalizedQuery) ||
        item.impact.toLowerCase().includes(normalizedQuery),
    );
  }, [helpData.dictionary, normalizedQuery]);

  const filteredMatrix = useMemo(() => {
    if (!normalizedQuery) return helpData.matrix;
    return helpData.matrix.filter(
      (item) =>
        item.scenario.toLowerCase().includes(normalizedQuery) ||
        item.outcome.toLowerCase().includes(normalizedQuery) ||
        item.recommendation.toLowerCase().includes(normalizedQuery) ||
        item.tags.some((tag) => tag.toLowerCase().includes(normalizedQuery)),
    );
  }, [helpData.matrix, normalizedQuery]);

  const showQuickstart = (tab === 'all' || tab === 'quickstart') && filteredQuickstart.length > 0;
  const showDictionary = (tab === 'all' || tab === 'dictionary') && filteredDictionary.length > 0;
  const showMatrix = (tab === 'all' || tab === 'matrix') && filteredMatrix.length > 0;
  const hasAnyResults = showQuickstart || showDictionary || showMatrix;

  return (
    <div className="space-y-6">
      {/* Header */}
      <div>
        <h1 className="m-0 text-2xl font-semibold tracking-tight" style={{ color: 'var(--text-primary)' }}>
          {t('help.title')}
        </h1>
        <p className="m-0 mt-1 text-sm" style={{ color: 'var(--text-secondary)' }}>
          {t('help.subtitle')}
        </p>
      </div>

      {/* Instant Search + Section Tabs */}
      <div className="surface-card space-y-3 p-4">
        <div className="relative">
          <Search
            className="pointer-events-none absolute top-1/2 left-3.5 h-4 w-4 -translate-y-1/2"
            style={{ color: 'var(--text-tertiary)' }}
          />
          <input
            type="text"
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              onClearFocusedTopic?.();
            }}
            placeholder={t('help.searchPlaceholder')}
            className="input-field w-full py-2.5 pr-9 pl-10 text-sm"
          />
          {query && (
            <button
              type="button"
              onClick={() => setQuery('')}
              aria-label={t('common.close')}
              className="btn-ghost absolute top-1/2 right-2 -translate-y-1/2 p-1"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          )}
        </div>

        <div className="flex flex-wrap gap-1.5">
          {(
            [
              { id: 'all', icon: null },
              { id: 'quickstart', icon: <Compass className="h-3.5 w-3.5" /> },
              { id: 'dictionary', icon: <BookOpen className="h-3.5 w-3.5" /> },
              { id: 'matrix', icon: <GitCompare className="h-3.5 w-3.5" /> },
            ] as const
          ).map((item) => {
            const active = tab === item.id;
            return (
              <button
                key={item.id}
                type="button"
                onClick={() => setTab(item.id)}
                className="inline-flex items-center gap-1.5 rounded-full px-3.5 py-1.5 text-xs font-medium transition-all"
                style={{
                  backgroundColor: active ? 'var(--accent-primary)' : 'var(--bg-subtle)',
                  color: active ? 'var(--text-on-accent)' : 'var(--text-secondary)',
                }}
              >
                {item.icon}
                {t(`help.tabs.${item.id}`)}
              </button>
            );
          })}
        </div>
      </div>

      {!hasAnyResults ? (
        <div className="surface-card p-10 text-center text-sm" style={{ color: 'var(--text-secondary)' }}>
          {t('help.noResults', { query })}
        </div>
      ) : (
        <div className="space-y-8">
          {/* Section 1: Quick Start */}
          {showQuickstart && (
            <section className="space-y-3">
              <div className="flex items-center gap-2">
                <Compass className="h-4 w-4" style={{ color: 'var(--accent-primary)' }} />
                <h2 className="m-0 text-base font-semibold" style={{ color: 'var(--text-primary)' }}>
                  {t('help.tabs.quickstart')}
                </h2>
              </div>
              <div className="grid gap-3.5 sm:grid-cols-2">
                {filteredQuickstart.map((item) => (
                  <div key={item.step} className="surface-card p-4">
                    <div className="flex items-start gap-3">
                      <span
                        className="flex h-7 w-7 shrink-0 items-center justify-center rounded-full text-xs font-semibold"
                        style={{
                          backgroundColor: 'var(--accent-primary-soft)',
                          color: 'var(--accent-primary)',
                        }}
                      >
                        {item.step}
                      </span>
                      <div>
                        <h3 className="m-0 text-sm font-semibold" style={{ color: 'var(--text-primary)' }}>
                          {item.title}
                        </h3>
                        <p className="m-0 mt-1 text-xs leading-relaxed" style={{ color: 'var(--text-secondary)' }}>
                          {item.body}
                        </p>
                      </div>
                    </div>
                  </div>
                ))}
              </div>
            </section>
          )}

          {/* Section 2: Field & Feature Dictionary */}
          {showDictionary && (
            <section className="space-y-3">
              <div className="flex items-center gap-2">
                <BookOpen className="h-4 w-4" style={{ color: 'var(--accent-primary)' }} />
                <h2 className="m-0 text-base font-semibold" style={{ color: 'var(--text-primary)' }}>
                  {t('help.tabs.dictionary')} ({filteredDictionary.length})
                </h2>
              </div>

              <div className="grid gap-3.5 md:grid-cols-2">
                {filteredDictionary.map((entry) => {
                  const isFocused = focusedTopicId === entry.id;
                  return (
                    <article
                      key={entry.id}
                      ref={(el) => {
                        if (el) topicRefs.current.set(entry.id, el);
                        else topicRefs.current.delete(entry.id);
                      }}
                      className="surface-card flex flex-col justify-between p-4 transition-all"
                      style={{
                        borderColor: isFocused ? 'var(--accent-primary)' : 'var(--border-subtle)',
                        boxShadow: isFocused
                          ? '0 0 0 3px var(--accent-primary-soft)'
                          : 'var(--shadow-sm)',
                      }}
                    >
                      <div>
                        <div className="mb-2 flex items-center justify-between gap-2">
                          <h3 className="m-0 text-sm font-semibold" style={{ color: 'var(--text-primary)' }}>
                            {entry.title}
                          </h3>
                          <span
                            className="shrink-0 rounded-full px-2.5 py-0.5 text-[11px] font-medium"
                            style={{
                              backgroundColor: 'var(--bg-subtle)',
                              color: 'var(--text-secondary)',
                            }}
                          >
                            {entry.category}
                          </span>
                        </div>
                        <p className="m-0 text-xs leading-relaxed" style={{ color: 'var(--text-secondary)' }}>
                          {entry.summary}
                        </p>
                      </div>

                      <div
                        className="mt-3.5 space-y-1.5 pt-3 text-xs"
                        style={{ borderTop: '1px solid var(--border-subtle)' }}
                      >
                        <div>
                          <strong style={{ color: 'var(--text-primary)' }}>{t('help.whenToUse')}:</strong>{' '}
                          <span style={{ color: 'var(--text-secondary)' }}>{entry.whenToUse}</span>
                        </div>
                        <div>
                          <strong style={{ color: 'var(--status-success)' }}>{t('help.impactLabel')}:</strong>{' '}
                          <span style={{ color: 'var(--text-secondary)' }}>{entry.impact}</span>
                        </div>
                      </div>
                    </article>
                  );
                })}
              </div>
            </section>
          )}

          {/* Section 3: Combination Matrix ("What happens if...") */}
          {showMatrix && (
            <section className="space-y-3">
              <div className="flex items-center gap-2">
                <GitCompare className="h-4 w-4" style={{ color: 'var(--accent-primary)' }} />
                <h2 className="m-0 text-base font-semibold" style={{ color: 'var(--text-primary)' }}>
                  {t('help.tabs.matrix')} ({filteredMatrix.length})
                </h2>
              </div>

              <div className="space-y-3">
                {filteredMatrix.map((row) => (
                  <article key={row.id} className="surface-card p-5">
                    <div className="flex flex-wrap items-center gap-2">
                      {row.tags.map((tag) => (
                        <span
                          key={tag}
                          className="rounded-full px-2.5 py-0.5 text-[11px] font-semibold"
                          style={{
                            backgroundColor: 'var(--accent-primary-soft)',
                            color: 'var(--accent-primary)',
                          }}
                        >
                          {tag}
                        </span>
                      ))}
                      <h3 className="m-0 text-sm font-semibold" style={{ color: 'var(--text-primary)' }}>
                        {row.scenario}
                      </h3>
                    </div>

                    <div className="mt-3 grid gap-3 md:grid-cols-2">
                      <div
                        className="rounded-xl border p-3 text-xs leading-relaxed"
                        style={{
                          backgroundColor: 'var(--bg-canvas)',
                          borderColor: 'var(--border-subtle)',
                        }}
                      >
                        <div
                          className="mb-1 text-[11px] font-semibold uppercase tracking-wide"
                          style={{ color: 'var(--text-tertiary)' }}
                        >
                          {t('help.combinationOutcome')}
                        </div>
                        <p className="m-0" style={{ color: 'var(--text-primary)' }}>
                          {row.outcome}
                        </p>
                      </div>

                      <div
                        className="rounded-xl border p-3 text-xs leading-relaxed"
                        style={{
                          backgroundColor: 'var(--status-success-soft)',
                          borderColor: 'var(--border-subtle)',
                        }}
                      >
                        <div
                          className="mb-1 inline-flex items-center gap-1 text-[11px] font-semibold uppercase tracking-wide"
                          style={{ color: 'var(--status-success)' }}
                        >
                          <ShieldCheck className="h-3.5 w-3.5" />
                          {t('help.combinationRecommendation')}
                        </div>
                        <p className="m-0" style={{ color: 'var(--text-primary)' }}>
                          {row.recommendation}
                        </p>
                      </div>
                    </div>
                  </article>
                ))}
              </div>
            </section>
          )}
        </div>
      )}
    </div>
  );
};

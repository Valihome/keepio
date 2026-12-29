import React, { createContext, useCallback, useContext, useEffect, useMemo, useState } from 'react';
import ro from './locales/ro.json';
import en from './locales/en.json';

export type Language = 'ro' | 'en';

export interface HelpQuickstartStep {
  step: string;
  title: string;
  body: string;
}

export interface HelpDictionaryEntry {
  id: string;
  category: string;
  title: string;
  summary: string;
  whenToUse: string;
  impact: string;
}

export interface HelpMatrixEntry {
  id: string;
  tags: string[];
  scenario: string;
  outcome: string;
  recommendation: string;
}

type LocaleBundle = typeof ro;

const BUNDLES: Record<Language, LocaleBundle> = { ro, en };
const STORAGE_KEY = 'keepio.language';

interface I18nContextValue {
  language: Language;
  setLanguage: (lang: Language) => void;
  hydrateLanguage: (serverLang: string) => void;
  t: (key: string, params?: Record<string, string | number>) => string;
  helpData: {
    quickstartSteps: HelpQuickstartStep[];
    dictionary: HelpDictionaryEntry[];
    matrix: HelpMatrixEntry[];
  };
}

const I18nContext = createContext<I18nContextValue | null>(null);

export function detectBrowserLanguage(): Language {
  if (typeof navigator === 'undefined') return 'ro';
  const candidates = navigator.languages?.length ? navigator.languages : [navigator.language];
  for (const raw of candidates) {
    const lower = (raw || '').toLowerCase();
    if (lower.startsWith('ro')) return 'ro';
    if (lower.startsWith('en')) return 'en';
  }
  return 'en';
}

function readInitialLanguage(): Language {
  try {
    const stored = window.localStorage.getItem(STORAGE_KEY);
    if (stored === 'ro' || stored === 'en') return stored;
  } catch {
    // Ignore storage errors
  }
  return detectBrowserLanguage();
}

function resolvePath(obj: unknown, path: string): unknown {
  return path.split('.').reduce<unknown>((acc, part) => {
    if (acc && typeof acc === 'object' && part in (acc as Record<string, unknown>)) {
      return (acc as Record<string, unknown>)[part];
    }
    return undefined;
  }, obj);
}

export const I18nProvider: React.FC<{ children: React.ReactNode }> = ({ children }) => {
  const [language, setLanguageState] = useState<Language>(readInitialLanguage);

  useEffect(() => {
    document.documentElement.lang = language;
  }, [language]);

  const setLanguage = useCallback((lang: Language) => {
    setLanguageState(lang);
    try {
      window.localStorage.setItem(STORAGE_KEY, lang);
    } catch {
      // Ignore storage errors
    }
  }, []);

  const hydrateLanguage = useCallback((serverLang: string) => {
    if (serverLang === 'ro' || serverLang === 'en') {
      // Respect a user's explicit local override only if we didn't get a server choice;
      // server SQLite is the source of truth once loaded.
      setLanguageState(serverLang);
      try {
        window.localStorage.setItem(STORAGE_KEY, serverLang);
      } catch {
        // Ignore storage errors
      }
    }
  }, []);

  const t = useCallback(
    (key: string, params?: Record<string, string | number>): string => {
      const value = resolvePath(BUNDLES[language], key) ?? resolvePath(BUNDLES.en, key);
      if (typeof value !== 'string') return key;
      if (!params) return value;
      return value.replace(/\{\{(\w+)\}\}/g, (_, token: string) =>
        params[token] !== undefined ? String(params[token]) : `{{${token}}}`,
      );
    },
    [language],
  );

  const helpData = useMemo(
    () => ({
      quickstartSteps: BUNDLES[language].help.quickstartSteps,
      dictionary: BUNDLES[language].help.dictionary,
      matrix: BUNDLES[language].help.matrix,
    }),
    [language],
  );

  const value = useMemo<I18nContextValue>(
    () => ({
      language,
      setLanguage,
      hydrateLanguage,
      t,
      helpData,
    }),
    [language, setLanguage, hydrateLanguage, t, helpData],
  );

  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>;
};

export function useI18n(): I18nContextValue {
  const ctx = useContext(I18nContext);
  if (!ctx) {
    throw new Error('useI18n must be used within I18nProvider');
  }
  return ctx;
}

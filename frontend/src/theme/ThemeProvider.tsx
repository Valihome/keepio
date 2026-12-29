import React, { createContext, useCallback, useContext, useEffect, useMemo, useState } from 'react';
import { isKnownTheme, THEME_REGISTRY, type ThemeDefinition, type ThemeId } from './themeRegistry';

const STORAGE_KEY = 'keepio.theme';

interface ThemeContextValue {
  theme: ThemeId;
  resolvedTheme: string;
  themes: ThemeDefinition[];
  setTheme: (next: ThemeId) => void;
  hydrateTheme: (serverTheme: string) => void;
}

const ThemeContext = createContext<ThemeContextValue | null>(null);

function getSystemPreference(): 'light' | 'dark' {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') {
    return 'light';
  }
  return window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
}

function readStoredTheme(): ThemeId {
  try {
    const stored = window.localStorage.getItem(STORAGE_KEY);
    if (stored && isKnownTheme(stored)) {
      return stored;
    }
  } catch {
    // Ignore storage errors in restricted contexts
  }
  return 'system';
}

export const ThemeProvider: React.FC<{ children: React.ReactNode }> = ({ children }) => {
  const [theme, setThemeState] = useState<ThemeId>(readStoredTheme);
  const [systemPref, setSystemPref] = useState<'light' | 'dark'>(getSystemPreference);

  useEffect(() => {
    const media = window.matchMedia('(prefers-color-scheme: dark)');
    const onChange = (event: MediaQueryListEvent) => {
      setSystemPref(event.matches ? 'dark' : 'light');
    };
    media.addEventListener('change', onChange);
    return () => media.removeEventListener('change', onChange);
  }, []);

  const resolvedTheme = theme === 'system' ? systemPref : theme;

  useEffect(() => {
    document.documentElement.setAttribute('data-theme', resolvedTheme);
  }, [resolvedTheme]);

  const setTheme = useCallback((next: ThemeId) => {
    setThemeState(next);
    try {
      window.localStorage.setItem(STORAGE_KEY, next);
    } catch {
      // Ignore storage errors
    }
  }, []);

  const hydrateTheme = useCallback((serverTheme: string) => {
    if (serverTheme && isKnownTheme(serverTheme)) {
      setThemeState(serverTheme);
      try {
        window.localStorage.setItem(STORAGE_KEY, serverTheme);
      } catch {
        // Ignore storage errors
      }
    }
  }, []);

  const value = useMemo<ThemeContextValue>(
    () => ({
      theme,
      resolvedTheme,
      themes: THEME_REGISTRY,
      setTheme,
      hydrateTheme,
    }),
    [theme, resolvedTheme, setTheme, hydrateTheme],
  );

  return <ThemeContext.Provider value={value}>{children}</ThemeContext.Provider>;
};

export function useTheme(): ThemeContextValue {
  const ctx = useContext(ThemeContext);
  if (!ctx) {
    throw new Error('useTheme must be used within ThemeProvider');
  }
  return ctx;
}

export type BuiltInThemeId = 'system' | 'light' | 'dark';
export type ExtraThemeId = 'graphite' | 'warm-paper';
export type ThemeId = BuiltInThemeId | ExtraThemeId | (string & {});

export interface ThemeDefinition {
  id: ThemeId;
  category: 'core' | 'extended';
  swatches: [string, string, string];
}

export const THEME_REGISTRY: ThemeDefinition[] = [
  {
    id: 'system',
    category: 'core',
    swatches: ['#f5f5f7', '#0f1014', '#0071e3'],
  },
  {
    id: 'light',
    category: 'core',
    swatches: ['#f5f5f7', '#ffffff', '#0071e3'],
  },
  {
    id: 'dark',
    category: 'core',
    swatches: ['#0f1014', '#18191f', '#2997ff'],
  },
  {
    id: 'graphite',
    category: 'extended',
    swatches: ['#141619', '#1d2025', '#5b8def'],
  },
  {
    id: 'warm-paper',
    category: 'extended',
    swatches: ['#f6f3ee', '#fdfbf7', '#b45309'],
  },
];

export function isKnownTheme(value: string): boolean {
  return THEME_REGISTRY.some((t) => t.id === value);
}

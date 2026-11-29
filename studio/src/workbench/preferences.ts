import { themeNames, type ThemeName } from '../design/generated/tokens';

export interface Preferences {
  theme: ThemeName;
  reducedMotion: boolean;
}

const storageKey = 'mipsion.studio.appearance.v1';
const defaults: Preferences = { theme: 'glass-dark', reducedMotion: false };

export function readPreferences(): Preferences {
  try {
    const stored: unknown = JSON.parse(localStorage.getItem(storageKey) ?? 'null');
    if (typeof stored !== 'object' || stored === null) return defaults;
    const value = stored as Partial<Preferences>;
    return {
      theme: themeNames.find((name) => name === value.theme) ?? defaults.theme,
      reducedMotion: value.reducedMotion === true,
    };
  } catch {
    return defaults;
  }
}

export function savePreferences(preferences: Preferences): void {
  try {
    localStorage.setItem(storageKey, JSON.stringify(preferences));
  } catch {
    // The current window still has its presentation preferences.
  }
}

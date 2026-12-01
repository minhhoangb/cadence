// Theme management: Light, Dark, or Sync with system.
// Sets `data-theme` attribute on <html> element to apply the corresponding CSS theme variables.
(() => {
  'use strict';

  const systemDark = window.matchMedia('(prefers-color-scheme: dark)');
  let themePref = 'system';  // 'light' | 'dark' | 'system'
  const listeners = [];

  function effectiveTheme() {
    return themePref === 'system' ? (systemDark.matches ? 'dark' : 'light') : themePref;
  }

  function applyTheme() {
    const theme = effectiveTheme();
    document.documentElement.dataset.theme = theme;
    listeners.forEach((fn) => fn(theme));
  }

  systemDark.addEventListener('change', () => {
    if (themePref === 'system') applyTheme();
  });

  window.Background = {
    setTheme(t) {
      themePref = ['light', 'dark'].includes(t) ? t : 'system';
      applyTheme();
    },
    onThemeChange(fn) {
      listeners.push(fn);
    },
    get theme() {
      return effectiveTheme();
    },
    get themePref() {
      return themePref;
    },
  };

  applyTheme();
})();

/**
 * The colour-scheme store.
 *
 * ## Why this replaces next-themes
 *
 * next-themes renders a `<script>` element into the React tree to resolve the
 * theme before paint. React 19 refuses to execute a script rendered from a
 * component and logs a warning on every load:
 *
 *   Encountered a script tag while rendering React component.
 *
 * The pre-paint work that script did is handled by an inline script in the root view
 * (`resources/views/app.html`), which runs before the bundle is parsed and cannot be beaten
 * by anything React does later. What is left for the app is to (a) keep the class in sync
 * when the user toggles or the OS preference changes, and (b) expose the resolved value so
 * the toggle can show the right icon. That is a store, not a provider, and it is the same
 * TanStack `Store` the rest of the app reads.
 *
 * ## Three states, not two
 *
 * `mode` is what the user chose — `light`, `dark`, or `system`. `resolved` is
 * what is actually on screen. The distinction matters: with `mode === 'system'`
 * a `mode === 'dark'` test is false while the page renders dark, so the toggle
 * would show the wrong icon and offer the wrong action.
 */

import { Store } from '@tanstack/store';

export type ThemeMode = 'light' | 'dark' | 'system';
export type ResolvedTheme = 'light' | 'dark';

/** The key the inline script in `resources/views/app.html` reads before first paint. */
const STORAGE_KEY = 'theme';
const DARK_QUERY = '(prefers-color-scheme: dark)';

export interface ThemeState {
  readonly mode: ThemeMode;
  readonly resolved: ResolvedTheme;
}

const systemIsDark = (): boolean =>
  typeof window !== 'undefined' && window.matchMedia(DARK_QUERY).matches;

const storedMode = (): ThemeMode => {
  try {
    const value = localStorage.getItem(STORAGE_KEY);
    // Anything other than an explicit choice means "follow the OS", which is
    // also what a first-time visitor should get.
    if (value === 'light' || value === 'dark') return value;
  } catch {
    /* localStorage blocked (private mode, embedded webview) — follow the OS */
  }
  return 'system';
};

const resolve = (mode: ThemeMode): ResolvedTheme => {
  if (mode === 'system') return systemIsDark() ? 'dark' : 'light';
  return mode;
};

/**
 * Write the class the stylesheet keys off.
 *
 * `colorScheme` is set too so the browser paints scrollbars, form controls and
 * the canvas behind the page in the matching scheme. Without it a dark page
 * gets a white overscroll area and light scrollbars.
 */
const paint = (resolved: ResolvedTheme): void => {
  const root = document.documentElement;
  root.classList.toggle('dark', resolved === 'dark');
  root.style.colorScheme = resolved;
};

export const themeStore = new Store<ThemeState>({
  mode: 'system',
  resolved: 'light',
});

/**
 * Kill transitions for one frame while the class flips.
 *
 * Without this, a toggle animates every `transition: background-color` on the
 * page at once and the swap reads as a smear rather than an instant change.
 */
const withoutTransitions = (): void => {
  const style = document.createElement('style');
  style.textContent =
    '*,*::before,*::after{-webkit-transition:none!important;-moz-transition:none!important;-o-transition:none!important;-ms-transition:none!important;transition:none!important}';
  document.head.appendChild(style);
  // Reading computed style forces the style to apply before it is removed.
  void window.getComputedStyle(document.body).opacity;
  setTimeout(() => style.remove(), 1);
};

const apply = (mode: ThemeMode, { animate }: { animate: boolean }): void => {
  const resolved = resolve(mode);
  if (animate) withoutTransitions();
  paint(resolved);
  themeStore.setState(() => ({ mode, resolved }));
};

/** Switch to an explicit theme, or back to following the OS. */
export const setTheme = (mode: ThemeMode): void => {
  apply(mode, { animate: true });
  try {
    localStorage.setItem(STORAGE_KEY, mode);
  } catch {
    /* not persisting is survivable; the page is already in the right theme */
  }
};

/**
 * Start the store and keep it in sync with the OS and with other tabs.
 *
 * Called once from `main.tsx` before render. Returns a teardown for symmetry,
 * though the app never unmounts its root.
 */
export const startTheme = (): (() => void) => {
  apply(storedMode(), { animate: false });

  const media = window.matchMedia(DARK_QUERY);
  const onSystemChange = (): void => {
    // An explicit choice outranks the OS: only a `system` mode repaints here.
    if (themeStore.state.mode === 'system') apply('system', { animate: false });
  };
  media.addEventListener('change', onSystemChange);

  const onStorage = (event: StorageEvent): void => {
    if (event.key !== STORAGE_KEY) return;
    const next: ThemeMode =
      event.newValue === 'light' || event.newValue === 'dark' ? event.newValue : 'system';
    apply(next, { animate: false });
  };
  window.addEventListener('storage', onStorage);

  return () => {
    media.removeEventListener('change', onSystemChange);
    window.removeEventListener('storage', onStorage);
  };
};

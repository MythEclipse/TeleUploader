/**
 * Theme toggle — flips light ↔ dark, and follows the OS preference until the
 * user chooses for themselves.
 *
 * Reads the RESOLVED theme, not the stored mode: with mode `system` the stored
 * value is the literal string `"system"`, so a `mode === "dark"` test is false
 * even while the page renders dark — the icon and the label would both be wrong.
 *
 * The control is a ui-sdk Button so it inherits the same press behaviour, focus
 * ring and pending handling as every other button in the chrome.
 */

import { useSelector } from '@tanstack/react-store';
import { Moon, Sun } from 'lucide-react';
import { setTheme, themeStore } from '../lib/theme';
import { Button } from './ui/button';

export function ThemeToggle(): React.JSX.Element {
  const resolved = useSelector(themeStore, (state) => state.resolved);
  const isDark = resolved === 'dark';
  const label = isDark ? 'Switch to light theme' : 'Switch to dark theme';

  return (
    <Button
      variant="ghost"
      size="icon"
      onClick={() => setTheme(isDark ? 'light' : 'dark')}
      aria-label={label}
      title={label}
      icon={isDark ? <Sun /> : <Moon />}
    />
  );
}

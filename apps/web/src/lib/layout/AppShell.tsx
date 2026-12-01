/**
 * The shared chrome: a sticky top bar with navigation, theme and account
 * controls.
 *
 * ## Why the header is translucent
 *
 * It sits over a page that scrolls, and an opaque bar would cut the content off
 * with a hard edge. The blur plus a 2px backdrop keeps the text legible without
 * a full-width shadow, which at this width reads as a divider nobody asked for.
 */

import { Link, Outlet, useRouterState } from '@tanstack/react-router';
import { Cloud, Files, LayoutDashboard } from 'lucide-react';
import { ThemeToggle } from '../../components/theme-toggle';
import { useActiveOrganization } from '../auth-store';
import { AuthControls } from './AuthControls';
import { OrgSwitcher } from './OrgSwitcher';

export const AppShell = (): React.JSX.Element => {
  const activeOrg = useActiveOrganization();
  const pathname = useRouterState({ select: (state) => state.location.pathname });
  const dashboardHref = activeOrg ? `/${activeOrg.slug}/dashboard` : null;

  /*
   * The app has exactly two destinations: the file browser and the dashboard.
   * Matching each link against its own href left BOTH unmarked on
   * `/<org>/<bucket>` — the file browser lives on a different URL shape from the
   * `Files` link's `/`. So the split is by destination, not by prefix: the
   * dashboard is current when the path is a dashboard, and files is current
   * otherwise.
   */
  const onDashboard = pathname.endsWith('/dashboard');

  return (
    <div className="flex min-h-dvh flex-col bg-canvas">
      <header className="sticky top-0 z-50 border-b border-hairline bg-canvas/80 backdrop-blur-md">
        <div className="mx-auto flex h-14 max-w-7xl items-center gap-2 px-4 sm:px-6">
          <Link
            to="/"
            className="mr-1 flex items-center gap-2 rounded-lg font-semibold tracking-tight text-ink no-underline transition-opacity hover:opacity-80"
          >
            <span className="flex size-7 items-center justify-center rounded-lg bg-brand text-brand-ink shadow-panel">
              <Cloud className="size-4" aria-hidden="true" />
            </span>
            <span className="text-[0.9375rem]">TeleUploader</span>
          </Link>

          <nav aria-label="Primary" className="flex items-center gap-0.5">
            <Link
              to="/"
              aria-current={onDashboard ? undefined : 'page'}
              data-current={onDashboard ? undefined : ''}
              className="nav-link"
            >
              <Files aria-hidden="true" />
              Files
            </Link>
            {dashboardHref ? (
              <Link
                to={dashboardHref}
                aria-current={onDashboard ? 'page' : undefined}
                data-current={onDashboard ? '' : undefined}
                className="nav-link"
              >
                <LayoutDashboard aria-hidden="true" />
                Dashboard
              </Link>
            ) : null}
          </nav>

          <div className="flex-1" />

          <div className="flex items-center gap-1.5">
            <OrgSwitcher />
            <ThemeToggle />
            <AuthControls />
          </div>
        </div>
      </header>

      <main className="flex-1">
        <Outlet />
      </main>
    </div>
  );
};

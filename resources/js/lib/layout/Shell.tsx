/**
 * The shared chrome: a sticky top bar with navigation, the workspace switcher, the theme
 * toggle and the account controls.
 *
 * ## Why the shell is a component and not a page
 *
 * Inertia re-renders the page component on every visit but keeps the layout mounted, so
 * the header does not flicker or lose its scroll position as the visitor moves between
 * pages. `app.tsx` wraps every resolved page in this shell for exactly that reason.
 *
 * ## Why the header is translucent
 *
 * It sits over a page that scrolls, and an opaque bar would cut the content off with a hard
 * edge. The blur plus a hairline keeps the text legible without a full-width shadow, which
 * at this width reads as a divider nobody asked for.
 */

import { Link, usePage } from '@inertiajs/react';
import { Cloud, Files, LayoutDashboard } from 'lucide-react';
import type { ReactNode } from 'react';

import { ThemeToggle } from '@/components/theme-toggle';
import { AccountControls } from '@/lib/layout/AccountControls';
import { OrgSwitcher } from '@/lib/layout/OrgSwitcher';
import type { SharedProps } from '@/lib/types';

export function Shell({ children }: { children: ReactNode }): React.JSX.Element {
    const page = usePage<SharedProps>();
    const { auth, appName } = page.props;
    const pathname = page.url;

    const activeOrg = auth.organizations[0] ?? null;
    const dashboardHref = activeOrg ? `/app/${activeOrg.slug}/dashboard` : null;

    /*
     * The app has exactly two destinations: the file browser and the dashboard. Matching
     * each link against its own href left BOTH unmarked on `/<org>/<bucket>` — the file
     * browser lives on a different URL shape from the `Files` link's `/`. So the split is by
     * destination, not by prefix: the dashboard is current when the path is a dashboard, and
     * files is current otherwise.
     */
    const onDashboard = pathname.endsWith('/dashboard');

    return (
        <div className="flex min-h-dvh flex-col bg-canvas">
            <header className="sticky top-0 z-50 border-b border-hairline bg-canvas/80 backdrop-blur-md">
                <div className="mx-auto flex h-14 max-w-7xl items-center gap-2 px-4 sm:px-6">
                    <Link
                        href="/"
                        className="mr-1 flex items-center gap-2 rounded-lg font-semibold tracking-tight text-ink no-underline transition-opacity hover:opacity-80"
                    >
                        <span className="flex size-7 items-center justify-center rounded-lg bg-brand text-brand-ink shadow-panel">
                            <Cloud className="size-4" aria-hidden="true" />
                        </span>
                        <span className="text-[0.9375rem]">{appName}</span>
                    </Link>

                    <nav aria-label="Primary" className="flex items-center gap-0.5">
                        <Link href="/" aria-current={onDashboard ? undefined : 'page'} className="nav-link">
                            <Files aria-hidden="true" />
                            Files
                        </Link>
                        {dashboardHref ? (
                            <Link
                                href={dashboardHref}
                                aria-current={onDashboard ? 'page' : undefined}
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
                        <AccountControls />
                    </div>
                </div>
            </header>

            <main className="flex-1">{children}</main>
        </div>
    );
}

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
import { Cloud, Files, LayoutDashboard, Upload as UploadIcon } from 'lucide-react';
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
     * Three destinations, each matched on its own shape rather than by prefix.
     *
     * Matching on prefix was wrong from the start: the file browser also lives on
     * `/<org>/<bucket>`, which shares no prefix with `/`, so `Files` went unmarked there. And
     * a plain `startsWith` on `/upload` would mark Upload current on `/uploadanything`, so the
     * comparison is on the exact path with its trailing slash trimmed.
     *
     * `Files` is therefore current on the explorer's own URL and on any bucket page — the two
     * shapes that show a file list — and on nothing else.
     */
    const onUpload = pathname.replace(/\/+$/, '') === '/upload';
    const onDashboard = pathname.endsWith('/dashboard');
    const onFiles = !onUpload && !onDashboard;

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

                    <nav aria-label="Primary" className="flex min-w-0 items-center gap-0.5 overflow-x-auto">
                        <Link href="/" aria-current={onFiles ? 'page' : undefined} className="nav-link">
                            <Files aria-hidden="true" />
                            <span className="hidden sm:inline">Files</span>
                        </Link>
                        <Link href="/upload" aria-current={onUpload ? 'page' : undefined} className="nav-link">
                            <UploadIcon aria-hidden="true" />
                            <span className="hidden sm:inline">Upload</span>
                        </Link>
                        {dashboardHref ? (
                            <Link
                                href={dashboardHref}
                                aria-current={onDashboard ? 'page' : undefined}
                                className="nav-link"
                            >
                                <LayoutDashboard aria-hidden="true" />
                                <span className="hidden sm:inline">Dashboard</span>
                            </Link>
                        ) : null}
                    </nav>

                    <div className="flex-1" />

                    <div className="flex shrink-0 items-center gap-1.5">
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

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
import { Files, LayoutDashboard, Upload as UploadIcon } from 'lucide-react';
import type { ReactNode } from 'react';

import { BrandMark } from '@/components/brand-mark';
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
        <div className="flex min-h-dvh min-w-0 flex-col bg-canvas">
            <header className="sticky top-0 z-50 border-b border-hairline bg-canvas/80 backdrop-blur-md">
                <div className="app-gutter flex min-h-14 flex-wrap items-center gap-x-2 gap-y-1 py-2 sm:flex-nowrap sm:py-0">
                    <Link
                        href="/"
                        className="mr-1 flex min-w-0 items-center gap-2 rounded-lg font-semibold tracking-tight text-ink no-underline transition-opacity hover:opacity-85"
                    >
                        <BrandMark size="sm" />
                        <span className="truncate text-[0.9375rem]">{appName}</span>
                        <span className="hidden rounded border border-hairline bg-panel-inset px-1.5 py-0.5 font-mono text-[0.625rem] font-semibold uppercase tracking-wider text-ink-soft sm:inline">
                            S3
                        </span>
                    </Link>

                    <nav aria-label="Primary" className="order-last flex w-full min-w-0 items-center gap-0.5 overflow-x-auto sm:order-none sm:w-auto">
                        <Link href="/" aria-current={onFiles ? 'page' : undefined} className="nav-link">
                            <Files aria-hidden="true" />
                            <span>Files</span>
                        </Link>
                        <Link href="/upload" aria-current={onUpload ? 'page' : undefined} className="nav-link">
                            <UploadIcon aria-hidden="true" />
                            <span>Upload</span>
                        </Link>
                        {dashboardHref ? (
                            <Link
                                href={dashboardHref}
                                aria-current={onDashboard ? 'page' : undefined}
                                className="nav-link"
                            >
                                <LayoutDashboard aria-hidden="true" />
                                <span>Dashboard</span>
                            </Link>
                        ) : null}
                    </nav>

                    <div className="hidden flex-1 sm:block" />

                    <div className="ml-auto flex shrink-0 items-center gap-1.5">
                        <OrgSwitcher />
                        <ThemeToggle />
                        <AccountControls />
                    </div>
                </div>
            </header>

            <main className="flex min-w-0 flex-1 flex-col">{children}</main>

            <footer className="border-t border-hairline bg-canvas/70">
                <div className="app-gutter flex flex-col items-start justify-between gap-3 py-5 text-xs text-ink-faint sm:flex-row sm:items-center">
                    <div className="flex min-w-0 items-start gap-2 sm:items-center">
                        <BrandMark size="xs" />
                        <span className="font-semibold text-ink-soft">{appName}</span>
                        <span aria-hidden="true">·</span>
                        <span>S3-compatible object storage backed by Telegram</span>
                    </div>
                    <div className="flex items-center gap-4">
                        <Link href="/" className="text-ink-soft no-underline hover:text-ink">
                            Files
                        </Link>
                        <Link href="/upload" className="text-ink-soft no-underline hover:text-ink">
                            Upload
                        </Link>
                        {dashboardHref ? (
                            <Link href={dashboardHref} className="text-ink-soft no-underline hover:text-ink">
                                Dashboard
                            </Link>
                        ) : null}
                    </div>
                </div>
            </footer>
        </div>
    );
}

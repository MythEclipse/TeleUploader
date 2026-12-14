/**
 * Sign in / sign out / account identity — the session controls in the top bar.
 *
 * Every state comes from the `auth` shared prop, so this component never fetches. That is
 * the point of shared props: the header and the page it sits above read the same facts, and
 * a page that renders a signed-in view cannot disagree with a header that renders a
 * signed-out one.
 */

import { usePage } from '@inertiajs/react';
import { LogOut } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { logout } from '@/lib/actions';
import type { SharedProps } from '@/lib/types';

/** First letter of the display name, for the avatar fallback. */
const initialOf = (label: string): string => label.trim().charAt(0).toUpperCase() || '?';

/** The name to show, falling back to the local part of the email. */
const accountLabel = (name: string, email: string): string => {
    if (name.trim().length > 0) return name;

    const localPart = email.split('@')[0];
    return localPart && localPart.length > 0 ? localPart : email;
};

export function AccountControls(): React.JSX.Element {
    const { auth } = usePage<SharedProps>().props;

    if (!auth.signedIn) {
        return auth.googleEnabled ? (
            <Button variant="primary" size="sm" render={<a href="/app/login" />}>
                Sign in
            </Button>
        ) : (
            <></>
        );
    }

    const label = accountLabel(auth.name ?? '', auth.email ?? '');

    return (
        <div className="flex items-center gap-1.5">
            <div className="flex items-center gap-1.5" title={auth.email ?? ''}>
                <span
                    className="flex size-6 items-center justify-center rounded-full bg-brand-soft text-[0.6875rem] font-semibold text-brand"
                    aria-hidden="true"
                >
                    {initialOf(label)}
                </span>
                <span className="hidden max-w-32 truncate text-[0.8125rem] font-medium text-ink sm:inline">
                    {label}
                </span>
            </div>

            {/*
              Only for a signed-in account that cannot write — a member with no workspace.
              A signed-out visitor is not "read-only": they have no identity to restrict.
            */}
            {!auth.canWrite ? (
                <span className="rounded border border-hairline px-1.5 py-0.5 text-[0.6875rem] text-ink-soft">
                    read-only
                </span>
            ) : null}

            <Button
                variant="ghost"
                size="sm"
                onClick={logout}
                title="Sign out"
                aria-label="Sign out"
                icon={<LogOut className="size-3.5" />}
            >
                <span className="sr-only">Sign out</span>
            </Button>
        </div>
    );
}

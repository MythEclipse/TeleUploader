/**
 * The workspace switcher.
 *
 * A signed-in caller may belong to more than one organization, and every page is scoped to
 * one of them by its URL. This control is a set of links rather than a `<select>`: switching
 * workspaces is a navigation, and a link is what a navigation should be.
 *
 * With one workspace — the common case — it renders nothing. A control that can only ever
 * show one option is noise in the header.
 */

import { usePage } from '@inertiajs/react';
import { Building2 } from 'lucide-react';

import type { SharedProps } from '@/lib/types';

export function OrgSwitcher(): React.JSX.Element | null {
    const { auth } = usePage<SharedProps>().props;

    if (auth.organizations.length <= 1) return null;

    return (
        <div className="flex items-center gap-1 rounded-lg border border-hairline bg-panel px-1 py-0.5">
            <Building2 className="size-3.5 text-ink-faint" aria-hidden="true" />
            <select
                aria-label="Switch workspace"
                className="w-20 min-w-0 truncate bg-transparent py-1 text-[0.8125rem] text-ink outline-none sm:w-auto sm:max-w-40"
                value={auth.organizations[0]?.slug ?? ''}
                onChange={(event) => {
                    const selected = auth.organizations.find((organization) => organization.slug === event.target.value);
                    if (!selected) return;
                    window.location.href = `/app/${encodeURIComponent(selected.slug)}/dashboard`;
                }}
            >
                {auth.organizations.map((organization) => (
                    <option key={organization.slug} value={organization.slug}>
                        {organization.name}
                    </option>
                ))}
            </select>
        </div>
    );
}

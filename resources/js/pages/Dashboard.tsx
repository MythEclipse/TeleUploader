/**
 * `GET /app/{orgSlug}/dashboard` — storage totals, per-bucket usage, S3 settings, credentials.
 *
 * Every number on this page is a prop the server computed, so the page cannot show a total
 * that disagrees with the bucket list beside it — both come from one render.
 */

import { Head, Link, usePage } from '@inertiajs/react';
import { Database, HardDrive, KeyRound, Plus } from 'lucide-react';
import { useState } from 'react';

import { PixelArtwork } from '@/components/brand-mark';
import { Button } from '@/components/ui/button';
import { createBucket, deleteCredential } from '@/lib/actions';
import { EmptyState } from '@/lib/components';
import { CredentialsPanel } from '@/lib/credentials-panel';
import { formatSize } from '@/lib/format';
import { IssuedCredentialNotice } from '@/lib/issued-credential';
import type {
    CredentialSummary,
    IssuedCredential,
    Organization,
    SharedProps,
    StorageEndpoint,
    StorageUsage,
} from '@/lib/types';

export interface DashboardProps {
    readonly orgSlug: string;
    readonly organization: Organization;
    readonly usage: StorageUsage;
    readonly endpoint: StorageEndpoint;
    readonly credentials: readonly CredentialSummary[];
    /** Present on the one render that follows issuing a key; `null` otherwise. */
    readonly issuedCredential?: IssuedCredential | null;
}

export default function Dashboard({
    orgSlug,
    organization,
    usage,
    endpoint,
    credentials,
    issuedCredential,
}: DashboardProps): React.JSX.Element {
    const { auth } = usePage<SharedProps>().props;

    /*
      The issued secret is server state for exactly one render, so it is copied into local
      state on mount and dismissed locally. Dismissing does not tell the server anything —
      the value is already gone from the session — it only removes the block from view.
    */
    const [secret, setSecret] = useState<IssuedCredential | null>(issuedCredential ?? null);
    const [creating, setCreating] = useState(false);
    const [bucketName, setBucketName] = useState('');

    const submitBucket = (): void => {
        const name = bucketName.trim();
        if (name.length === 0) return;
        createBucket({ orgSlug, name });
        setBucketName('');
        setCreating(false);
    };

    return (
        <>
            <Head title={`${organization.name} — Dashboard`} />

            <div className="mx-auto max-w-7xl px-4 py-8 sm:px-6">
                <header className="mb-6">
                    <span className="tu-pixel-badge mb-2">Workspace</span>
                    <h1 className="text-xl font-semibold tracking-tight text-ink">Dashboard</h1>
                    <p className="mt-1 text-sm text-ink-soft">
                        Storage usage and S3 access for {organization.name}.
                    </p>
                </header>

                {secret ? (
                    <IssuedCredentialNotice
                        credential={secret}
                        endpoint={endpoint}
                        onDismiss={() => setSecret(null)}
                    />
                ) : null}

                <div className="mb-6 grid gap-3 sm:grid-cols-3">
                    <Stat
                        icon={<HardDrive className="size-4" />}
                        label="Storage used"
                        value={formatSize(usage.totalBytes)}
                    />
                    <Stat
                        icon={<Database className="size-4" />}
                        label="Objects"
                        value={usage.totalObjects.toLocaleString()}
                    />
                    <Stat
                        icon={<KeyRound className="size-4" />}
                        label="Buckets"
                        value={usage.bucketCount.toLocaleString()}
                    />
                </div>

                <section className="panel mb-6">
                    <div className="flex items-center justify-between border-b border-hairline px-4 py-3">
                        <h2 className="text-sm font-semibold text-ink">Buckets</h2>
                        {auth.canWrite ? (
                            <Button
                                variant="primary"
                                size="sm"
                                icon={<Plus className="size-3.5" />}
                                onClick={() => setCreating((open) => !open)}
                                aria-expanded={creating}
                            >
                                New bucket
                            </Button>
                        ) : null}
                    </div>

                    {/*
                      The create form is inline rather than a modal: naming a bucket is one
                      field, and a dialog for one field is a click the visitor does not need
                      to spend. It also keeps the list visible while they type, so they can
                      see a name they already used.
                    */}
                    {creating ? (
                        <form
                            className="flex flex-wrap items-center gap-2 border-b border-hairline px-4 py-3"
                            onSubmit={(event) => {
                                event.preventDefault();
                                submitBucket();
                            }}
                        >
                            <label className="sr-only" htmlFor="new-bucket-name">
                                Bucket name
                            </label>
                            <input
                                id="new-bucket-name"
                                autoFocus
                                value={bucketName}
                                onChange={(event) => setBucketName(event.target.value)}
                                placeholder="Bucket name"
                                className="min-w-0 flex-1 rounded-control border border-control-line bg-panel-inset px-2.5 py-1.5 text-sm text-ink placeholder:text-ink-faint focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-brand"
                            />
                            <Button type="submit" variant="primary" size="sm" disabled={bucketName.trim().length === 0}>
                                Create
                            </Button>
                            <Button
                                type="button"
                                variant="ghost"
                                size="sm"
                                onClick={() => {
                                    setCreating(false);
                                    setBucketName('');
                                }}
                            >
                                Cancel
                            </Button>
                        </form>
                    ) : null}

                    {usage.buckets.length === 0 ? (
                        <div className="p-4">
                            <EmptyState
                                artwork={<PixelArtwork kind="empty-vault" alt="" decorative size={84} />}
                                title="No buckets yet"
                                description="Create a bucket to start storing objects."
                            />
                        </div>
                    ) : (
                        <div className="overflow-x-auto">
                            {/*
                              Width hints, so the name column absorbs the slack.

                              With `w-full` and no widths the three columns came out 500 / 338 /
                              392 px — measured — so `Objects` was a number pinned to the right
                              edge of a 338px cell, a long way from the bucket it belongs to.
                              Giving the numerics a small fixed basis and letting the name take
                              the rest keeps each row readable as one line.
                            */}
                            <table className="w-full table-fixed text-sm">
                                <colgroup>
                                    <col />
                                    <col className="w-24" />
                                    <col className="w-28" />
                                </colgroup>
                                <thead>
                                    <tr className="border-b border-hairline text-left text-xs text-ink-faint">
                                        <th className="px-4 py-2 font-medium">Bucket</th>
                                        <th className="px-4 py-2 text-right font-medium">Objects</th>
                                        <th className="px-4 py-2 text-right font-medium">Size</th>
                                    </tr>
                                </thead>
                                <tbody>
                                    {usage.buckets.map((bucket) => (
                                        <tr
                                            key={bucket.bucket}
                                            className="border-b border-hairline last:border-0 hover:bg-panel-hover"
                                        >
                                            <td className="truncate px-4 py-2.5">
                                                <Link
                                                    href={`/app/${orgSlug}/b/${encodeURIComponent(bucket.bucket)}`}
                                                    className="font-medium text-ink no-underline hover:text-brand"
                                                    title={bucket.bucket}
                                                >
                                                    {bucket.bucket}
                                                </Link>
                                            </td>
                                            <td className="px-4 py-2.5 text-right tabular-nums text-ink-soft">
                                                {bucket.objects.toLocaleString()}
                                            </td>
                                            <td className="px-4 py-2.5 text-right tabular-nums text-ink-soft">
                                                {formatSize(bucket.bytes)}
                                            </td>
                                        </tr>
                                    ))}
                                </tbody>
                            </table>
                        </div>
                    )}
                </section>

                <CredentialsPanel
                    orgSlug={orgSlug}
                    endpoint={endpoint}
                    credentials={credentials}
                    canWrite={auth.canWrite}
                    onRevoke={(id: string) => deleteCredential({ orgSlug, id })}
                />
            </div>
        </>
    );
}

function Stat({
    icon,
    label,
    value,
}: {
    icon: React.ReactNode;
    label: string;
    value: string;
}): React.JSX.Element {
    return (
        <div className="panel flex items-center gap-3 p-4">
            <span className="flex size-9 items-center justify-center rounded-lg bg-brand-soft text-brand">
                {icon}
            </span>
            <div>
                <div className="text-xs text-ink-faint">{label}</div>
                <div className="text-base font-semibold tabular-nums text-ink">{value}</div>
            </div>
        </div>
    );
}

/**
 * `GET /{orgSlug}/dashboard` — storage totals, per-bucket usage, S3 settings, credentials.
 *
 * Every number on this page is a prop the server computed, so the page cannot show a total
 * that disagrees with the bucket list beside it — both come from one render.
 */

import { Head, Link, usePage } from '@inertiajs/react';
import { Database, HardDrive, KeyRound, Plus } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { deleteCredential } from '@/lib/actions';
import { EmptyState } from '@/lib/components';
import { CredentialsPanel } from '@/lib/credentials-panel';
import { formatSize } from '@/lib/format';
import type {
    CredentialSummary,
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
}

export default function Dashboard({
    orgSlug,
    organization,
    usage,
    endpoint,
    credentials,
}: DashboardProps): React.JSX.Element {
    const { auth } = usePage<SharedProps>().props;

    return (
        <>
            <Head title={`${organization.name} — Dashboard`} />

            <div className="mx-auto max-w-7xl px-4 py-8 sm:px-6">
                <header className="mb-6">
                    <h1 className="text-xl font-semibold tracking-tight text-ink">Dashboard</h1>
                    <p className="mt-1 text-sm text-ink-soft">
                        Storage usage and S3 access for {organization.name}.
                    </p>
                </header>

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
                        <Button
                            variant="primary"
                            size="sm"
                            icon={<Plus className="size-3.5" />}
                            render={<Link href={`/app/${orgSlug}/dashboard`} />}
                        >
                            New bucket
                        </Button>
                    </div>

                    {usage.buckets.length === 0 ? (
                        <div className="p-4">
                            <EmptyState
                                icon={<Database className="size-5" />}
                                title="No buckets yet"
                                description="Create a bucket to start storing objects."
                            />
                        </div>
                    ) : (
                        <table className="w-full text-sm">
                            <thead>
                                <tr className="border-b border-hairline text-left text-xs text-ink-faint">
                                    <th className="px-4 py-2 font-medium">Bucket</th>
                                    <th className="px-4 py-2 text-right font-medium">Objects</th>
                                    <th className="px-4 py-2 text-right font-medium">Size</th>
                                </tr>
                            </thead>
                            <tbody>
                                {usage.buckets.map((bucket) => (
                                    <tr key={bucket.bucket} className="border-b border-hairline last:border-0">
                                        <td className="px-4 py-2.5">
                                            <Link
                                                href={`/app/${orgSlug}/b/${encodeURIComponent(bucket.bucket)}`}
                                                className="font-medium text-ink no-underline hover:text-brand"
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

/**
 * `GET /{orgSlug}/{bucketName}` — one bucket's objects, with upload and navigation.
 *
 * ## Why the prefix lives in the URL
 *
 * `?prefix=` is the folder the visitor is in. Keeping it in the query string means a folder
 * is a real address: it survives a reload, it can be linked, and the browser's back button
 * walks back up the tree. A client-side variable would lose all three.
 *
 * ## Why the listing is a prop
 *
 * The server reads the prefix and returns exactly that page of objects. The component never
 * fetches, so there is no state where the header says one prefix and the rows belong to
 * another — they arrive together.
 */

import { Head, Link, router } from '@inertiajs/react';
import { ArrowLeft, Folder, Upload } from 'lucide-react';

import { PixelArtwork } from '@/components/brand-mark';
import { Button } from '@/components/ui/button';
import { EmptyState } from '@/lib/components';
import { formatDate, formatSize } from '@/lib/format';
import { parentPrefix } from '@/lib/prefix';
import { QuickUpload } from '@/lib/quick-upload';
import type { BucketSummary, ObjectListing, Organization } from '@/lib/types';

export interface BucketProps {
    readonly orgSlug: string;
    readonly bucketName: string;
    readonly prefix: string;
    readonly organization: Organization;
    readonly buckets: readonly BucketSummary[];
    /**
     * The listing, exactly as `services::usage::list_objects` builds it.
     *
     * This used to be typed as `{ objects, prefixes, truncated }` — a shape the server has
     * never sent. The handler returns `{ bucket, prefix, folders, files }`, so `objects.objects`
     * was `undefined` and the first `files.length` threw: the bucket page crashed for every
     * signed-in visitor. `ObjectListing` in `lib/types` already described the real shape; this
     * page just was not using it.
     */
    readonly objects: ObjectListing;
}

export default function Bucket({
    orgSlug,
    bucketName,
    prefix,
    objects,
}: BucketProps): React.JSX.Element {
    const files = objects.files;
    const prefixes = objects.folders;

    /** Navigates to a folder by rewriting only the prefix, so the route stays the same. */
    const openPrefix = (nextPrefix: string): void => {
        router.get(
            `/app/${orgSlug}/b/${encodeURIComponent(bucketName)}`,
            nextPrefix ? { prefix: nextPrefix } : {},
            { preserveScroll: true, preserveState: true },
        );
    };

    const parent = parentPrefix(prefix);
    const isEmpty = files.length === 0 && prefixes.length === 0;

    return (
        <>
            <Head title={`${bucketName} — ${prefix || 'root'}`} />

            <div className="app-page">
                <header className="mb-5 flex flex-wrap items-center gap-2">
                    <div className="min-w-0 flex-1">
                        <div className="flex items-center gap-1.5 text-xs text-ink-faint">
                            <Link
                                href={`/app/${orgSlug}/dashboard`}
                                className="no-underline hover:text-ink"
                            >
                                Dashboard
                            </Link>
                            <span aria-hidden="true">/</span>
                            <span className="truncate text-ink-soft">{bucketName}</span>
                            {prefix ? (
                                <>
                                    <span aria-hidden="true">/</span>
                                    <span className="truncate text-ink-soft">{prefix}</span>
                                </>
                            ) : null}
                        </div>
                        <h1 className="mt-1 truncate text-xl font-semibold tracking-tight text-ink">
                            {prefix ? prefix.replace(/\/$/, '').split('/').pop() : bucketName}
                        </h1>
                    </div>

                    {prefix ? (
                        <Button
                            variant="ghost"
                            size="sm"
                            icon={<ArrowLeft className="size-3.5" />}
                            onClick={() => openPrefix(parent)}
                        >
                            Up
                        </Button>
                    ) : null}

                    <Button
                        variant="primary"
                        size="sm"
                        icon={<Upload className="size-3.5" />}
                        render={<a href={`#upload`} />}
                    >
                        Upload
                    </Button>
                </header>

                <QuickUpload orgSlug={orgSlug} bucket={bucketName} prefix={prefix} />

                {isEmpty ? (
                    <EmptyState
                        artwork={<PixelArtwork kind="empty-vault" alt="" decorative size={84} />}
                        title="This folder is empty"
                        description="Upload a file to put something here."
                    />
                ) : (
                    <div className="panel mt-4 overflow-x-auto">
                        <table className="w-full min-w-[36rem] table-fixed text-sm">
                            <thead>
                                <tr className="border-b border-hairline text-left text-xs text-ink-faint">
                                    <th className="px-4 py-2 font-medium">Name</th>
                                    <th className="w-28 px-4 py-2 text-right font-medium">Size</th>
                                    <th className="w-44 px-4 py-2 text-right font-medium">Modified</th>
                                </tr>
                            </thead>
                            <tbody>
                                {prefixes.map((folder) => {
                                    const name = folder.replace(prefix, '').replace(/\/$/, '');
                                    return (
                                        <tr
                                            key={folder}
                                            className="cursor-pointer border-b border-hairline last:border-0 hover:bg-panel-hover"
                                            onClick={() => openPrefix(folder)}
                                        >
                                            <td className="px-4 py-2.5">
                                                <span className="flex items-center gap-2 break-all font-medium text-ink">
                                                    <Folder
                                                        className="size-3.5 shrink-0 text-brand"
                                                        aria-hidden="true"
                                                    />
                                                    {name}
                                                </span>
                                            </td>
                                            <td className="px-4 py-2.5 text-right text-ink-faint">—</td>
                                            <td className="px-4 py-2.5 text-right text-ink-faint">—</td>
                                        </tr>
                                    );
                                })}

                                {files.map((file) => (
                                    <tr
                                        key={file.key}
                                        className="border-b border-hairline last:border-0 hover:bg-panel-hover"
                                    >
                                        <td className="px-4 py-2.5">
                                            <a
                                                href={`/f/${encodeURIComponent(file.publicId)}`}
                                                className="block truncate text-ink no-underline hover:text-brand"
                                                title={file.key.replace(prefix, '')}
                                            >
                                                {file.key.replace(prefix, '')}
                                            </a>
                                        </td>
                                        <td className="px-4 py-2.5 text-right tabular-nums text-ink-soft">
                                            {formatSize(file.sizeBytes)}
                                        </td>
                                        <td className="px-4 py-2.5 text-right text-ink-soft">
                                            {formatDate(file.createdAt)}
                                        </td>
                                    </tr>
                                ))}
                            </tbody>
                        </table>
                    </div>
                )}
            </div>
        </>
    );
}

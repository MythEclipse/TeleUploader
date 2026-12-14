/**
 * `GET /` — the public file explorer, with the public uploader.
 *
 * Anyone can read this page and anyone can upload from it. The rows are files the operator
 * chose to share, and the page needs no session, which is why it is the one page rendered
 * without a tenant in the URL.
 *
 * ## Why the uploader is ALSO on `/upload`
 *
 * The upload endpoint is public — it takes no session and no key — so the surface that uses
 * it belongs where the public already is, and a visitor who arrives to browse should be able
 * to upload without navigating away. That is why the form stays here.
 *
 * It is not the ONLY place it belongs, though, which is what this page used to claim. A
 * visitor who was handed this site's address wants to put a file somewhere and had no URL to
 * open and no link to click: the feature existed and could not be found. `/upload` is that
 * URL, and the header links to it from every page. Both surfaces render the same component,
 * so there is still one implementation to keep correct.
 *
 * ## Why the list is a page prop
 *
 * The server reads it and Inertia carries it, so the page renders with its data already
 * present and there is no empty-then-populated flash. The uploader refreshes this prop after
 * a successful upload, which is why `files` is a prop and not a fetch the uploader owns.
 */

import { Head, router } from '@inertiajs/react';
import { Cloud } from 'lucide-react';

import { EmptyState } from '@/lib/components';
import { PublicFileTable } from '@/lib/public-file-table';
import { PublicUploader } from '@/lib/public-uploader';
import type { PublicFile } from '@/lib/types';

export interface HomeProps {
    readonly files: readonly PublicFile[];
    readonly signedIn: boolean;
}

export default function Home({ files, signedIn }: HomeProps): React.JSX.Element {
    return (
        <>
            <Head title="Files" />

            <div className="mx-auto max-w-7xl px-4 py-8 sm:px-6">
                <header className="mb-6">
                    <h1 className="text-xl font-semibold tracking-tight text-ink">Shared files</h1>
                    <p className="mt-1 text-sm text-ink-soft">
                        {signedIn
                            ? 'Files published from your workspaces. Upload below, or open a workspace for buckets.'
                            : 'Upload a file and share the link. Files anyone can download.'}
                    </p>
                </header>

                {/*
                 * The uploader sits above the list because it is the page's one action, and a
                 * visitor arriving to share a file should not have to scroll past a table to
                 * find it. `onUploaded` reloads only `files`: the upload cannot change the
                 * session or the workspace list, so re-reading those would be a wasted query.
                 */}
                <div className="mb-6">
                    <PublicUploader onUploaded={() => router.reload({ only: ['files'] })} />
                </div>

                {files.length === 0 ? (
                    <EmptyState
                        icon={<Cloud className="size-5" />}
                        title="No shared files yet"
                        description="Uploaded files appear here once they are published."
                    />
                ) : (
                    <PublicFileTable files={files} />
                )}
            </div>
        </>
    );
}

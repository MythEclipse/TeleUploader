/**
 * `GET /` — the public file explorer.
 *
 * Anyone can read this page. The rows are files the operator chose to share, and the page
 * needs no session, which is why it is the one page rendered without a tenant in the URL.
 *
 * The list is a page prop, not a fetch: the server reads it and Inertia carries it, so the
 * page renders with its data already present and there is no empty-then-populated flash.
 */

import { Head } from '@inertiajs/react';
import { Cloud } from 'lucide-react';

import { EmptyState } from '@/lib/components';
import { PublicFileTable } from '@/lib/public-file-table';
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
                            ? 'Files published from your workspaces. Open a workspace to upload.'
                            : 'Files anyone can download. Sign in to upload your own.'}
                    </p>
                </header>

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

/**
 * `GET /upload` — the public uploader, on its own page.
 *
 * ## Why this exists beside the one on `/`
 *
 * The uploader was only ever embedded inside the file list, so the only way to reach it was
 * to land on the explorer and scroll past a table you did not come for. That is fine for a
 * visitor who arrives to browse, and wrong for the far more common case: someone who was
 * handed this site's address and wants to put a file somewhere. They had no URL to open and
 * no link to click — the feature existed and could not be found.
 *
 * A dedicated page fixes both halves: `/upload` is addressable (it can be pasted, bookmarked,
 * or printed on a card) and it is reachable from the header on every page. The embedded copy
 * on `/` stays, because a visitor who *is* browsing should not have to navigate away to
 * upload — the two are the same component, so there is one implementation to keep correct.
 *
 * ## Why the page carries no file list
 *
 * The point of a separate page is a single action with nothing competing for attention. The
 * listing is one click away through the header, and a result the uploader just produced is
 * shown inline by the component itself, so nothing about the flow needs the table.
 */

import { Head, Link } from '@inertiajs/react';
import { Files } from 'lucide-react';

import { BrandMark } from '@/components/brand-mark';
import { PublicUploader } from '@/lib/public-uploader';

export interface UploadProps {
    readonly signedIn: boolean;
}

export default function Upload({ signedIn }: UploadProps): React.JSX.Element {
    return (
        <>
            <Head title="Upload Files" />

            <div className="mx-auto w-full max-w-2xl px-4 py-10 sm:px-6">
                <header className="mb-6 flex items-start gap-3.5">
                    <BrandMark size="md" className="mt-0.5" />
                    <div className="min-w-0">
                        <span className="tu-pixel-badge mb-2">Public Relay</span>
                        <h1 className="text-xl font-semibold tracking-tight text-ink">
                            Upload a file
                        </h1>
                        <p className="mt-1 text-sm text-ink-soft">
                            {signedIn
                                ? 'Drop a file below and share the link. It is stored the same way a dashboard upload is.'
                                : 'Drop a file below and share the link. No account needed.'}
                        </p>
                    </div>
                </header>

                <PublicUploader />

                <p className="mt-6 text-sm text-ink-faint">
                    <Link
                        href="/"
                        className="inline-flex items-center gap-1.5 rounded-md font-medium text-ink-soft underline-offset-4 hover:text-ink hover:underline"
                    >
                        <Files className="size-3.5" aria-hidden="true" />
                        Browse shared files
                    </Link>
                </p>
            </div>
        </>
    );
}

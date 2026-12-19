/**
 * The page Inertia renders when a request fails.
 *
 * `HandleInertiaRequests::error_page()` names this component, so a framework error is
 * answered with a page object rather than a bare HTML document. That matters for more than
 * looks: if an error left Inertia for a plain document, the next client-side navigation
 * would tear down the app and reload the whole thing.
 *
 * ## Status and message come from Inertia's own props
 *
 * The server sends `status` and, in debug builds, the message. Neither is invented here —
 * showing a fixed "Something went wrong" would hide a 404 behind the same text as a 500,
 * and the two need different actions from the reader.
 */

import { Head, Link } from '@inertiajs/react';

import { PixelArtwork } from '@/components/brand-mark';

export interface ErrorProps {
    readonly status?: number;
    readonly message?: string;
}

/** The heading for a status, or a neutral one when the status is not one we name. */
const headingFor = (status: number): string => {
    switch (status) {
        case 403:
            return 'Not allowed';
        case 404:
            return 'Not found';
        case 419:
            return 'Page expired';
        case 429:
            return 'Too many requests';
        case 503:
            return 'Unavailable';
        default:
            return 'Something went wrong';
    }
};

export default function Error({ status = 500, message }: ErrorProps): React.JSX.Element {
    return (
        <>
            <Head title={`${status} — ${headingFor(status)}`} />

            <div className="flex min-h-[70dvh] items-center justify-center px-4">
                <div className="panel w-full max-w-md p-6 text-center">
                    <div className="tu-pixel-frame mx-auto mb-4 inline-flex overflow-hidden p-1.5">
                        <PixelArtwork kind="error-signal" alt="" decorative size={92} />
                    </div>
                    <p className="text-4xl font-semibold tabular-nums tracking-tight text-ink-faint">
                        {status}
                    </p>
                    <h1 className="mt-2 text-base font-semibold tracking-tight text-ink">
                        {headingFor(status)}
                    </h1>

                    {/*
                      Only rendered when the server chose to send it — a production build
                      does not, and an empty paragraph would leave a gap.
                    */}
                    {message ? <p className="mt-2 text-sm text-ink-soft">{message}</p> : null}

                    <Link
                        href="/"
                        className="mt-5 inline-flex items-center justify-center rounded-lg bg-brand px-3 py-1.5 text-sm font-medium text-brand-ink no-underline transition-opacity hover:opacity-90"
                    >
                        Back to files
                    </Link>
                </div>
            </div>
        </>
    );
}

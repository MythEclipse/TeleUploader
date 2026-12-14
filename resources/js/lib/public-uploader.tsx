/**
 * The public uploader: drop a file, get a link, share it.
 *
 * ## Why this is not `QuickUpload`
 *
 * `QuickUpload` uploads into a bucket through an S3 presign, and that presign endpoint does
 * not exist on the server — the component is wired to a route the Rust port never wrote, so
 * every upload through it fails. It also needs a workspace and a bucket, which a visitor
 * does not have.
 *
 * This posts to `POST /api/upload`, the route the TypeScript service exposed and this port
 * restored, and it needs no session: the server stores the file and answers with the link.
 *
 * ## Why XHR again
 *
 * Same reason as `QuickUpload`: `fetch` has no upload-progress event, and a multi-megabyte
 * upload with no progress bar looks like a hung page. This is the one place where the older
 * API is the correct one.
 *
 * ## Why the URL is absolute
 *
 * The response's `download_url` is built by the server from its own `BASE_URL`, so the link
 * a visitor copies works from anywhere. Rebuilding it here from `window.location` would
 * produce a link that only works on the host the visitor happens to be using — wrong behind
 * a proxy, and wrong on a preview deployment.
 */

import { useStore } from '@tanstack/react-store';
import { Store } from '@tanstack/store';
import {
    createFileInputController,
    FileInput,
    FileInputDropzone,
    FileInputTrigger,
} from '@ui-sdk/react/file-input';
import { Check, CloudUpload, Copy, ExternalLink, Loader2, TriangleAlert, X } from 'lucide-react';
import { useState } from 'react';

import { Button } from '@/components/ui/button';
import { Progress } from '@/components/ui/primitive';
import { formatSize } from '@/lib/format';

/** What the server answers with. Field names are the endpoint's own, snake_case. */
interface UploadResult {
    readonly public_id: string;
    readonly file_name: string;
    readonly mime_type: string;
    readonly size_bytes: number;
    readonly file_type: string;
    readonly created_at: string;
    readonly download_url: string;
}

/** One file being uploaded, or the result of one. */
interface Slot {
    readonly id: string;
    readonly name: string;
    readonly size: number;
    readonly loaded: number;
    readonly phase: 'sending' | 'done' | 'failed';
    readonly error: string | null;
    readonly result: UploadResult | null;
}

interface UploadState {
    readonly slots: readonly Slot[];
}

const store = new Store<UploadState>({ slots: [] });

/** In-flight requests, keyed by slot id. Not render data, so not in the store. */
const requests = new Map<string, XMLHttpRequest>();

const picker = createFileInputController();

const patchSlot = (id: string, change: Partial<Slot>): void => {
    store.setState((state) => ({
        slots: state.slots.map((slot) => (slot.id === id ? { ...slot, ...change } : slot)),
    }));
};

/**
 * The error message from a failed response.
 *
 * The route answers `{"error": "…"}` for every refusal it makes itself, and a validation
 * failure answers `{"errors": {field: [messages]}}`. Both are read here so the user sees the
 * server's own sentence — "over the upload limit" — instead of a bare status code.
 */
const readError = async (response: Response): Promise<string> => {
    try {
        const body: unknown = await response.json();

        if (typeof body === 'object' && body !== null) {
            const record = body as Record<string, unknown>;

            if (typeof record.error === 'string' && record.error.length > 0) return record.error;

            if (typeof record.errors === 'object' && record.errors !== null) {
                const messages = Object.values(record.errors as Record<string, unknown>)
                    .flatMap((value) => (Array.isArray(value) ? value : [value]))
                    .filter((value): value is string => typeof value === 'string');

                if (messages.length > 0) return messages.join(' ');
            }
        }
    } catch {
        // A body that is not JSON is the framework's own error page; the status is all there
        // is to report, and the caller appends it.
    }

    return `The upload was refused (${response.status}).`;
};

/**
 * Uploads one file and records the result in its slot.
 *
 * The body is `multipart/form-data` with the file under `file` and its name under
 * `fileName`, which is the shape the TypeScript endpoint accepted. `FormData` sets the
 * multipart boundary itself, so no `content-type` header is set here — setting one by hand
 * omits the boundary and the server cannot parse the form.
 */
const uploadOne = async (file: File, id: string): Promise<void> => {
    const form = new FormData();
    form.append('file', file, file.name);
    form.append('fileName', file.name);

    await new Promise<void>((resolve) => {
        const xhr = new XMLHttpRequest();
        requests.set(id, xhr);

        xhr.open('POST', '/api/upload', true);

        xhr.upload.addEventListener('progress', (event) => {
            if (!event.lengthComputable) return;
            patchSlot(id, { loaded: event.loaded });
        });

        xhr.addEventListener('load', () => {
            requests.delete(id);

            if (xhr.status >= 200 && xhr.status < 300) {
                try {
                    const result = JSON.parse(xhr.responseText) as UploadResult;
                    patchSlot(id, { phase: 'done', loaded: file.size, result });
                } catch {
                    patchSlot(id, {
                        phase: 'failed',
                        error: 'The server answered with something that is not a file record.',
                    });
                }

                resolve();
                return;
            }

            // The status and body are already in hand, so the message is built without a
            // second request.
            const body = new Response(xhr.responseText, {
                status: xhr.status,
                headers: { 'content-type': xhr.getResponseHeader('content-type') ?? 'application/json' },
            });

            void readError(body).then((message) => {
                patchSlot(id, { phase: 'failed', error: message });
                resolve();
            });
        });

        xhr.addEventListener('error', () => {
            requests.delete(id);
            patchSlot(id, { phase: 'failed', error: 'The upload failed: the network dropped.' });
            resolve();
        });

        xhr.addEventListener('abort', () => {
            requests.delete(id);
            patchSlot(id, { phase: 'failed', error: 'Cancelled.' });
            resolve();
        });

        xhr.send(form);
    });
};

/** One row: the file's name, its progress, and the link once it is stored. */
function SlotRow({ slot }: { slot: Slot }): React.JSX.Element {
    const [copied, setCopied] = useState(false);

    const copy = async (url: string): Promise<void> => {
        try {
            await navigator.clipboard.writeText(url);
            setCopied(true);
            // Reset after a moment so a second copy is not silently a no-op that looks
            // identical to the first.
            window.setTimeout(() => setCopied(false), 2000);
        } catch {
            // A browser that refuses clipboard access still shows the link below, which the
            // user can select by hand. Nothing to report.
        }
    };

    return (
        <div className="rounded-lg border border-hairline p-3">
            <div className="flex items-center gap-2">
                <span className="min-w-0 flex-1 truncate text-sm text-ink">{slot.name}</span>
                <span className="text-xs tabular-nums text-ink-faint">{formatSize(slot.size)}</span>

                {slot.phase === 'sending' ? (
                    <Loader2 className="size-3.5 animate-spin text-ink-faint" aria-label="Uploading" />
                ) : null}

                {slot.phase === 'sending' ? (
                    <Button
                        variant="ghost"
                        size="iconSm"
                        aria-label={`Cancel ${slot.name}`}
                        onClick={() => requests.get(slot.id)?.abort()}
                        icon={<X className="size-3.5" />}
                    >
                        <span className="sr-only">Cancel</span>
                    </Button>
                ) : null}
            </div>

            {slot.phase === 'sending' && slot.size > 0 ? (
                <Progress
                    value={Math.round((slot.loaded / slot.size) * 100)}
                    label={`Uploading ${slot.name}`}
                    className="mt-2"
                />
            ) : null}

            {slot.phase === 'failed' && slot.error ? (
                <p className="mt-1.5 flex items-start gap-1 text-xs text-danger">
                    <TriangleAlert className="mt-0.5 size-3 shrink-0" aria-hidden="true" />
                    {slot.error}
                </p>
            ) : null}

            {slot.phase === 'done' && slot.result ? (
                <div className="mt-2 space-y-1.5">
                    <p className="flex items-center gap-1 text-xs text-success">
                        <Check className="size-3" aria-hidden="true" />
                        Stored. Anyone with the link can download it.
                    </p>

                    <div className="flex items-center gap-1.5">
                        <input
                            type="text"
                            readOnly
                            value={slot.result.download_url}
                            aria-label={`Download link for ${slot.result.file_name}`}
                            className="min-w-0 flex-1 rounded-md border border-hairline bg-panel-inset px-2 py-1 font-mono text-xs text-ink-soft"
                            onFocus={(event) => event.currentTarget.select()}
                        />

                        <Button
                            variant="secondary"
                            size="sm"
                            onClick={() => void copy(slot.result?.download_url ?? '')}
                            icon={copied ? <Check className="size-3.5" /> : <Copy className="size-3.5" />}
                        >
                            {copied ? 'Copied' : 'Copy'}
                        </Button>

                        <Button
                            variant="ghost"
                            size="iconSm"
                            aria-label="Open the link"
                            onClick={() => window.open(slot.result?.download_url, '_blank', 'noopener')}
                            icon={<ExternalLink className="size-3.5" />}
                        >
                            <span className="sr-only">Open</span>
                        </Button>
                    </div>
                </div>
            ) : null}
        </div>
    );
}

export interface PublicUploaderProps {
    /**
     * Called once after a batch of uploads finishes, so the page can refresh its listing.
     *
     * It fires after the whole batch rather than per file: the listing is one query, and
     * reloading it once per file in a multi-file drop would be N round trips for one result.
     */
    readonly onUploaded?: () => void;
}

export function PublicUploader({ onUploaded }: PublicUploaderProps): React.JSX.Element {
    const slots = useStore(store, (state) => state.slots);
    const active = slots.some((slot) => slot.phase === 'sending');

    const start = async (files: readonly File[]): Promise<void> => {
        if (files.length === 0) return;
        picker.clear();

        const created: Slot[] = files.map((file) => ({
            id: `${file.name}-${file.size}-${file.lastModified}-${Math.random().toString(36).slice(2)}`,
            name: file.name,
            size: file.size,
            loaded: 0,
            phase: 'sending',
            error: null,
            result: null,
        }));

        store.setState((state) => ({ slots: [...state.slots, ...created] }));

        // Sequential, not parallel: every upload writes to the same Telegram chat, and
        // concurrent large streams make per-file progress meaningless.
        for (const [index, file] of files.entries()) {
            const slot = created[index];
            if (!slot) continue;
            await uploadOne(file, slot.id);
        }

        // One refresh for the whole batch, and only when at least one file actually landed:
        // a batch that failed entirely cannot have changed the listing.
        if (store.state.slots.some((slot) => slot.phase === 'done')) onUploaded?.();
    };

    const clearFinished = (): void => {
        store.setState((state) => ({ slots: state.slots.filter((slot) => slot.phase === 'sending') }));
    };

    const hasFinished = slots.some((slot) => slot.phase !== 'sending');

    return (
        <section className="panel p-4" aria-label="Upload files">
            {/*
              The dashed outline belongs to ui-sdk's dropzone, which already draws
              `1px dashed var(--ui-input)`. Wrapping it in a second `border-dashed` drew two
              concentric dashed rectangles — visible in the screenshot as a doubled edge.
              The wrapper therefore carries only the tint and the radius; the dropzone owns
              the border.

              `max-w-none` undoes ui-sdk's `max-width: 24rem` on `[data-slot="file-input"]`.
              Measured on production: the dropzone was 384px inside a 1232px panel, so ~70%
              of the card was dead space. The cap suits a sidebar form, not a full-width card.
            */}
            <FileInput
                controller={picker}
                multiple
                onValueChange={(files: File[]) => void start(files)}
                className="max-w-none rounded-lg bg-panel-inset p-4"
            >
                <FileInputDropzone className="flex flex-col items-center gap-2 py-6 text-center">
                    <CloudUpload className="size-7 text-ink-faint" aria-hidden="true" />
                    <p className="text-sm text-ink-soft">
                        Drop a file here, paste it, or{' '}
                        <FileInputTrigger className="font-medium text-brand underline">
                            choose a file
                        </FileInputTrigger>
                    </p>
                    <p className="text-xs text-ink-faint">
                        You get a link you can share. No account needed.
                    </p>
                </FileInputDropzone>
            </FileInput>

            {slots.length > 0 ? (
                <div className="mt-3 space-y-2">
                    <div className="flex items-center justify-between">
                        <span className="text-xs font-medium text-ink-soft">
                            {active ? 'Uploading…' : 'Uploads'}
                        </span>
                        {hasFinished ? (
                            <Button variant="ghost" size="sm" onClick={clearFinished}>
                                Clear finished
                            </Button>
                        ) : null}
                    </div>

                    {slots.map((slot) => (
                        <SlotRow key={slot.id} slot={slot} />
                    ))}
                </div>
            ) : null}
        </section>
    );
}

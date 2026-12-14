/**
 * Upload into the bucket page's current prefix.
 *
 * ## Why this posts to a page route and not an S3 presign
 *
 * This component used to call `/api/v1/buckets/{bucket}/presign`, expect `{url, headers}`,
 * and PUT the file itself. That route has never existed in this port — `git log -S presign`
 * finds only the deleted TypeScript client — so every upload from the bucket page answered
 * 404 and the progress bar never left "signing".
 *
 * Presigning is also the wrong shape here. It would require the browser to hold a
 * short-lived S3 credential and speak SigV4, and the server would then verify a signature it
 * minted. A plain authenticated `POST` with the file in a multipart form is one request, one
 * CSRF check, and no credential in the browser at all.
 *
 * ## Why the credentials come from the session
 *
 * The bucket page is rendered for a signed-in member, so the server already knows who they
 * are. The handler resolves the tenant from the session and refuses a slug the caller is not
 * a member of, so the URL cannot be used to write into someone else's bucket.
 *
 * ## Progress needs XHR
 *
 * `fetch` exposes no upload progress event, so this uses `XMLHttpRequest`. That is the one
 * place in the frontend where the older API is the correct choice.
 */

import { router, usePage } from '@inertiajs/react';
import { useStore } from '@tanstack/react-store';
import { Store } from '@tanstack/store';
import {
    createFileInputController,
    FileInput,
    FileInputDropzone,
    FileInputTrigger,
} from '@ui-sdk/react/file-input';
import { CloudUpload, Loader2, TriangleAlert, X } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { Progress } from '@/components/ui/primitive';
import { formatSize } from '@/lib/format';
import type { SharedProps } from '@/lib/types';

/** One in-flight or finished upload. */
interface Slot {
    readonly id: string;
    readonly name: string;
    readonly size: number;
    readonly loaded: number;
    readonly phase: 'sending' | 'done' | 'failed';
    readonly error: string | null;
}

interface UploadState {
    readonly slots: readonly Slot[];
}

const store = new Store<UploadState>({ slots: [] });

/**
 * Abort handles, keyed by slot id, kept outside the store: an `AbortController` is not
 * render data, and putting it in state would make every progress tick produce a new store
 * object holding the same controller.
 */
const controllers = new Map<string, XMLHttpRequest>();

const picker = createFileInputController();

const patch = (change: Partial<UploadState>): void => {
    store.setState((state) => ({ ...state, ...change }));
};

/** The prefix a key belongs at, with exactly one separator. */
const keyFor = (prefix: string, name: string): string =>
    prefix ? `${prefix.replace(/\/?$/, '/')}${name}` : name;

/** The error message a failed response carries, or a status-based fallback. */
const readError = async (xhr: XMLHttpRequest): Promise<string> => {
    try {
        const body: unknown = JSON.parse(xhr.responseText);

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
        // Not JSON: the status is all there is to report.
    }

    return `Upload failed (${xhr.status}).`;
};

/**
 * Uploads one file into the bucket.
 *
 * `FormData` sets the multipart boundary itself, so no `content-type` header is set — doing
 * so by hand omits the boundary and the server cannot parse the form. The CSRF token comes
 * from the shared props, because `PreventRequestForgery` refuses a POST without it.
 */
const uploadOne = async (params: {
    file: File;
    prefix: string;
    orgSlug: string;
    bucket: string;
    id: string;
    csrfToken: string;
}): Promise<void> => {
    const patchSlot = (change: Partial<Slot>): void => {
        patch({
            slots: store.state.slots.map((slot) => (slot.id === params.id ? { ...slot, ...change } : slot)),
        });
    };

    const form = new FormData();
    form.append('file', params.file, params.file.name);
    form.append('key', keyFor(params.prefix, params.file.name));
    form.append('_token', params.csrfToken);

    await new Promise<void>((resolve) => {
        const xhr = new XMLHttpRequest();
        controllers.set(params.id, xhr);

        xhr.open(
            'POST',
            `/app/${encodeURIComponent(params.orgSlug)}/b/${encodeURIComponent(params.bucket)}/upload`,
            true,
        );

        // Same-origin, and the token above proves intent; this header makes the framework's
        // same-origin check pass without depending on the browser sending it.
        xhr.setRequestHeader('X-Requested-With', 'XMLHttpRequest');

        xhr.upload.addEventListener('progress', (event) => {
            if (!event.lengthComputable) return;
            patchSlot({ loaded: event.loaded });
        });

        xhr.addEventListener('load', () => {
            controllers.delete(params.id);

            if (xhr.status >= 200 && xhr.status < 300) {
                patchSlot({ phase: 'done', loaded: params.file.size });
                resolve();
                return;
            }

            void readError(xhr).then((message) => {
                patchSlot({ phase: 'failed', error: message });
                resolve();
            });
        });

        xhr.addEventListener('error', () => {
            controllers.delete(params.id);
            patchSlot({ phase: 'failed', error: 'Upload failed: the network dropped.' });
            resolve();
        });

        xhr.addEventListener('abort', () => {
            controllers.delete(params.id);
            patchSlot({ phase: 'failed', error: 'Cancelled.' });
            resolve();
        });

        xhr.send(form);
    });
};

export interface QuickUploadProps {
    readonly orgSlug: string;
    readonly bucket: string;
    readonly prefix: string;
}

export function QuickUpload({ orgSlug, bucket, prefix }: QuickUploadProps): React.JSX.Element {
    const slots = useStore(store, (state) => state.slots);
    const active = slots.some((slot) => slot.phase === 'sending');
    const { csrfToken } = usePage<SharedProps>().props;

    const start = async (files: readonly File[]): Promise<void> => {
        if (files.length === 0) return;
        picker.clear();

        const newSlots: Slot[] = files.map((file) => ({
            id: `${file.name}-${file.size}-${file.lastModified}-${Math.random().toString(36).slice(2)}`,
            name: file.name,
            size: file.size,
            loaded: 0,
            phase: 'sending',
            error: null,
        }));

        patch({ slots: [...store.state.slots, ...newSlots] });

        // Sequential, not parallel: the endpoint writes to one Telegram chat, and concurrent
        // multi-hundred-MB streams make per-file progress meaningless.
        for (const [index, file] of files.entries()) {
            const slot = newSlots[index];
            if (!slot) continue;
            await uploadOne({ file, prefix, orgSlug, bucket, id: slot.id, csrfToken });
        }

        // Refresh the page's props so the new objects appear. `only` keeps the reload to the
        // listing, rather than re-reading usage and credentials that cannot have changed.
        router.reload({ only: ['objects'] });
    };

    const dismiss = (): void => patch({ slots: [] });

    return (
        <div className="panel p-4">
            <FileInput
                controller={picker}
                multiple
                onValueChange={(files: File[]) => void start(files)}
                className="rounded-lg border border-dashed border-hairline bg-panel-2 p-4"
            >
                <FileInputDropzone className="flex flex-col items-center gap-2 py-4 text-center">
                    <CloudUpload className="size-6 text-ink-faint" aria-hidden="true" />
                    <p className="text-sm text-ink-soft">
                        Drop files here, paste, or{' '}
                        <FileInputTrigger className="font-medium text-brand underline">
                            choose a file
                        </FileInputTrigger>
                    </p>
                    <p className="text-xs text-ink-faint">
                        {prefix ? `Uploading into ${prefix}` : `Uploading into ${bucket}`}
                    </p>
                </FileInputDropzone>
            </FileInput>

            {slots.length > 0 ? (
                <div className="mt-3 space-y-2">
                    <div className="flex items-center justify-between">
                        <span className="text-xs font-medium text-ink-soft">
                            {active ? 'Uploading…' : 'Uploads'}
                        </span>
                        {!active ? (
                            <Button variant="ghost" size="sm" onClick={dismiss}>
                                Clear
                            </Button>
                        ) : null}
                    </div>

                    {slots.map((slot) => (
                        <div key={slot.id} className="rounded-lg border border-hairline p-2.5">
                            <div className="flex items-center gap-2">
                                <span className="min-w-0 flex-1 truncate text-xs text-ink">
                                    {slot.name}
                                </span>
                                <span className="text-xs tabular-nums text-ink-faint">
                                    {formatSize(slot.size)}
                                </span>

                                {slot.phase === 'sending' ? (
                                    <Loader2
                                        className="size-3.5 animate-spin text-ink-faint"
                                        aria-label="Uploading"
                                    />
                                ) : null}

                                {slot.phase === 'sending' ? (
                                    <Button
                                        variant="ghost"
                                        size="iconSm"
                                        aria-label={`Cancel ${slot.name}`}
                                        onClick={() => controllers.get(slot.id)?.abort()}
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
                                    className="mt-1.5"
                                />
                            ) : null}

                            {slot.phase === 'failed' && slot.error ? (
                                <p className="mt-1 flex items-center gap-1 text-xs text-danger">
                                    <TriangleAlert className="size-3" aria-hidden="true" />
                                    {slot.error}
                                </p>
                            ) : null}
                        </div>
                    ))}
                </div>
            ) : null}
        </div>
    );
}

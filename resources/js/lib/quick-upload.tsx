/**
 * Upload into the bucket page's current prefix.
 *
 * ## Why this is a raw PUT and not an Inertia visit
 *
 * An upload is a binary stream with progress events. Inertia visits carry form data through
 * an XHR it owns, but they do not expose upload progress, and a page render is the wrong
 * answer to a file that may take minutes. So an upload goes straight to the S3 surface —
 * the same endpoint `aws s3 cp` and rclone use — and the page reloads its props afterwards.
 *
 * ## Why the credentials come from the session, not the clipboard
 *
 * The bucket page is rendered for a signed-in member, so the server already knows who they
 * are. Signing the PUT happens server-side through a short-lived presign, which means no S3
 * secret ever reaches the browser. A client that pasted its own key would be a different
 * flow (and the credentials panel documents it separately).
 *
 * ## Progress needs XHR
 *
 * `fetch` exposes no upload progress event, so this uses `XMLHttpRequest`. That is the one
 * place in the frontend where the older API is the correct choice.
 */

import { router } from '@inertiajs/react';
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

/** One in-flight or finished upload. */
interface Slot {
    readonly id: string;
    readonly name: string;
    readonly size: number;
    readonly loaded: number;
    readonly phase: 'signing' | 'sending' | 'done' | 'failed';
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

/**
 * Signs and uploads one file.
 *
 * The presign is a page-independent JSON call: it answers with a URL and the headers the
 * PUT must carry. Nothing about it needs a page render, so it is a `fetch`.
 */
const uploadOne = async (params: {
    file: File;
    prefix: string;
    orgSlug: string;
    bucket: string;
    id: string;
}): Promise<void> => {
    const patchSlot = (change: Partial<Slot>): void => {
        patch({
            slots: store.state.slots.map((slot) => (slot.id === params.id ? { ...slot, ...change } : slot)),
        });
    };

    try {
        const key = keyFor(params.prefix, params.file.name);

        const signResponse = await fetch(
            `/api/v1/buckets/${encodeURIComponent(params.bucket)}/presign?org=${encodeURIComponent(params.orgSlug)}`,
            {
                method: 'POST',
                headers: { 'content-type': 'application/json' },
                body: JSON.stringify({ key, contentType: params.file.type || 'application/octet-stream' }),
            },
        );

        if (!signResponse.ok) {
            patchSlot({ phase: 'failed', error: `Could not sign the upload (${signResponse.status}).` });
            return;
        }

        const signed: { url: string; headers?: Record<string, string> } = await signResponse.json();

        patchSlot({ phase: 'sending' });

        await new Promise<void>((resolve, reject) => {
            const xhr = new XMLHttpRequest();
            controllers.set(params.id, xhr);

            xhr.open('PUT', signed.url, true);
            for (const [header, value] of Object.entries(signed.headers ?? {})) {
                xhr.setRequestHeader(header, value);
            }
            if (params.file.type) xhr.setRequestHeader('content-type', params.file.type);

            xhr.upload.addEventListener('progress', (event) => {
                if (!event.lengthComputable) return;
                patchSlot({ loaded: event.loaded });
            });

            xhr.addEventListener('load', () => {
                if (xhr.status >= 200 && xhr.status < 300) {
                    patchSlot({ phase: 'done', loaded: params.file.size });
                    resolve();
                } else {
                    patchSlot({ phase: 'failed', error: `Upload failed (${xhr.status}).` });
                    reject(new Error(`Upload failed (${xhr.status}).`));
                }
            });

            xhr.addEventListener('error', () => {
                patchSlot({ phase: 'failed', error: 'Upload failed: the network dropped.' });
                reject(new Error('network'));
            });

            xhr.addEventListener('abort', () => {
                patchSlot({ phase: 'failed', error: 'Cancelled.' });
                reject(new Error('cancelled'));
            });

            xhr.send(params.file);
        });
    } catch {
        // Each failure path already wrote its own message into the slot; nothing to add.
    } finally {
        controllers.delete(params.id);
    }
};

export interface QuickUploadProps {
    readonly orgSlug: string;
    readonly bucket: string;
    readonly prefix: string;
}

export function QuickUpload({ orgSlug, bucket, prefix }: QuickUploadProps): React.JSX.Element {
    const slots = useStore(store, (state) => state.slots);
    const active = slots.some((slot) => slot.phase === 'signing' || slot.phase === 'sending');

    const start = async (files: readonly File[]): Promise<void> => {
        if (files.length === 0) return;
        picker.clear();

        const newSlots: Slot[] = files.map((file) => ({
            id: `${file.name}-${file.size}-${file.lastModified}-${Math.random().toString(36).slice(2)}`,
            name: file.name,
            size: file.size,
            loaded: 0,
            phase: 'signing',
            error: null,
        }));

        patch({ slots: [...store.state.slots, ...newSlots] });

        // Sequential, not parallel: the endpoint writes to one Telegram chat, and concurrent
        // multi-hundred-MB streams make per-file progress meaningless.
        for (const [index, file] of files.entries()) {
            const slot = newSlots[index];
            if (!slot) continue;
            await uploadOne({ file, prefix, orgSlug, bucket, id: slot.id });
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

                                {slot.phase === 'signing' || slot.phase === 'sending' ? (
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

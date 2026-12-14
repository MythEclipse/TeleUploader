/**
 * Quick upload — the public homepage's unauthenticated upload surface.
 *
 * ## What this talks to
 *
 * `POST /api/upload`, the deployment's public data plane. No session, no
 * bucket, no tenant: the file lands in the shared public listing and gets a
 * `/f/:public_id` link. That is a different contract from the dashboard's
 * bucket upload, which is why it calls `uploadPublicFile` rather than
 * `uploadObject`.
 *
 * ## Why a TanStack Store and not component state
 *
 * The project bans React state hooks. Progress arrives from an XHR callback
 * several times a second, so the state has to be readable from that callback
 * without a stale closure — a module-level store gives the callback a stable
 * `setState` and re-renders only the subscribers.
 *
 * ## Why FileInput replaced the hand-rolled picker
 *
 * The previous version opened the picker by looking up `#quick-upload-input` in
 * the document and calling `.click()` on it. That works, but it means the drop
 * target and the picker are two unrelated elements with duplicated file-reading
 * logic, and the size limits live nowhere — the server rejects an oversized file
 * only after the whole thing has been uploaded. `FileInput` owns the input, the
 * drop target and the paste target as one unit, and `validate` rejects a file
 * before a byte leaves the browser.
 *
 * ## The limits are per kind, which is why `validate` is not `maxSize`
 *
 * Photos are capped at 10 MB and everything else at 2 GB. `maxSize` is one
 * number, so it would either let a 2 GB photo through or block a legitimate
 * large video. `validate` gets the file and decides.
 */

import { useQueryClient } from '@tanstack/react-query';
import { useSelector } from '@tanstack/react-store';
import { Store } from '@tanstack/store';
import { Collapsible, CollapsiblePanel, CollapsibleTrigger } from '@ui-sdk/react/collapsible';
import {
  createFileInputController,
  FileInput,
  FileInputDropzone,
  FileInputTrigger,
} from '@ui-sdk/react/file-input';
import {
  Check,
  ChevronDown,
  CloudUpload,
  Copy,
  Link2,
  Loader2,
  TriangleAlert,
  Upload,
  X,
} from 'lucide-react';
import { Button } from '../components/ui/button';
import { Progress } from '../components/ui/primitive';
import { ApiError, type PublicUploadResult, uploadPublicFile } from './client';
import { formatSize } from './format';

const PHOTO_LIMIT = 10 * 1024 * 1024;
const FILE_LIMIT = 2 * 1024 * 1024 * 1024;

/** One in-flight or finished upload. */
interface Slot {
  readonly id: string;
  readonly name: string;
  readonly size: number;
  readonly loaded: number;
  readonly phase: 'sending' | 'storing' | 'done' | 'failed';
  readonly error: string | null;
  readonly result: PublicUploadResult | null;
}

interface QuickUploadState {
  readonly open: boolean;
  readonly slots: readonly Slot[];
  readonly copiedId: string | null;
  /** Why a file never left the browser. Cleared as soon as another file is accepted. */
  readonly rejected: string | null;
  /** The clipboard refused the last copy, so the button says so instead of nothing. */
  readonly copyFailed: boolean;
}

const store = new Store<QuickUploadState>({
  open: false,
  slots: [],
  copiedId: null,
  rejected: null,
  copyFailed: false,
});

/**
 * Abort handles for in-flight uploads, keyed by slot id.
 *
 * Deliberately outside the store: an `AbortController` is not render data, and
 * putting it in state would make every progress tick produce a new store object
 * holding the same controller.
 */
const controllers = new Map<string, AbortController>();

const picker = createFileInputController();

const patch = (change: Partial<QuickUploadState>): void => {
  store.setState((state) => ({ ...state, ...change }));
};

/** One file per call: the endpoint accepts a single `file` field. */
const uploadOne = async (
  file: File,
  id: string,
  signal: AbortSignal,
): Promise<PublicUploadResult | null> => {
  const patchSlot = (change: Partial<Slot>): void => {
    patch({
      slots: store.state.slots.map((slot) => (slot.id === id ? { ...slot, ...change } : slot)),
    });
  };

  try {
    const result = await uploadPublicFile({
      file,
      signal,
      onProgress: (loaded, total) => {
        if (!Number.isFinite(total) || total <= 0) return;
        patchSlot({ loaded, phase: loaded >= total ? 'storing' : 'sending' });
      },
    });
    patchSlot({ phase: 'done', loaded: file.size, result, error: null });
    return result;
  } catch (error) {
    // `uploadPublicFile` reports a user-triggered abort as ApiError(0, "cancelled"),
    // so the message is what distinguishes it from a real network failure.
    const cancelled = error instanceof ApiError && error.message.toLowerCase().includes('cancel');
    patchSlot({
      phase: 'failed',
      error: cancelled ? 'Cancelled.' : messageOf(error),
    });
    return null;
  }
};

const messageOf = (error: unknown): string => {
  if (error instanceof Error) return error.message || 'Upload failed';
  return 'Upload failed';
};

/**
 * The public upload panel.
 *
 * A disclosure in the hero, on ui-sdk's Collapsible: the trigger reports
 * `aria-expanded` and owns `aria-controls` for the panel, so the open state is
 * announced rather than inferred from a rotating chevron.
 */
export function QuickUpload(): React.JSX.Element {
  const queryClient = useQueryClient();
  const open = useSelector(store, (state) => state.open);
  const slots = useSelector(store, (state) => state.slots);
  const copiedId = useSelector(store, (state) => state.copiedId);
  const rejected = useSelector(store, (state) => state.rejected);
  const copyFailed = useSelector(store, (state) => state.copyFailed);

  const active = slots.some((slot) => slot.phase === 'sending' || slot.phase === 'storing');

  const start = async (files: readonly File[]): Promise<void> => {
    if (files.length === 0) return;
    picker.clear();
    patch({ rejected: null });

    const newSlots: Slot[] = files.map((file) => ({
      id: `${file.name}-${file.size}-${file.lastModified}-${Math.random().toString(36).slice(2)}`,
      name: file.name,
      size: file.size,
      loaded: 0,
      phase: 'sending',
      error: null,
      result: null,
    }));
    patch({ slots: [...store.state.slots, ...newSlots], open: true });

    // Sequential, not parallel: the endpoint writes to one Telegram chat, and
    // concurrent multi-hundred-MB streams make per-file progress meaningless.
    for (const [index, file] of files.entries()) {
      const slot = newSlots[index];
      if (slot === undefined) continue;
      const controller = new AbortController();
      controllers.set(slot.id, controller);
      await uploadOne(file, slot.id, controller.signal);
      controllers.delete(slot.id);
    }

    await queryClient.invalidateQueries({ queryKey: ['public-files'] });
  };

  const copyLink = async (slot: Slot): Promise<void> => {
    if (!slot.result) return;
    try {
      await navigator.clipboard.writeText(slot.result.download_url);
      patch({ copiedId: slot.id, copyFailed: false });
    } catch {
      /*
       * A blocked clipboard (an insecure origin, a denied permission, an
       * unfocused document) used to fail silently: the button never changed and
       * the user was left assuming the link was copied. Say so instead, and the
       * URL next to it is already selectable.
       */
      patch({ copiedId: null, copyFailed: true });
    }
  };

  return (
    <Collapsible
      open={open}
      onOpenChange={(next) => patch({ open: next })}
      className="panel mx-auto mt-6 w-full max-w-2xl overflow-hidden text-left"
    >
      <CollapsibleTrigger className="flex w-full items-center gap-2.5 px-4 py-3 text-left transition-colors hover:bg-panel-hover">
        <span className="flex size-8 shrink-0 items-center justify-center rounded-lg bg-brand-soft text-brand">
          <Upload className="size-4" aria-hidden="true" />
        </span>
        <span className="min-w-0 flex-1">
          <span className="block text-[0.8125rem] font-semibold text-ink">Quick upload</span>
          <span className="block text-xs text-ink-soft">
            No account needed — files go to the public listing and get a shareable link.
          </span>
        </span>
        <ChevronDown
          className={`size-4 shrink-0 text-ink-faint transition-transform duration-200 ${
            open ? 'rotate-180' : ''
          }`}
          aria-hidden="true"
        />
      </CollapsibleTrigger>

      <CollapsiblePanel className="border-t border-hairline p-4">
        <FileInput
          multiple
          controller={picker}
          /* web.css caps the file-input root at 24rem; the panel is wider, so
             without this the dropzone sat in the left half of its own card. */
          className="w-full max-w-none"
          validate={(file) => {
            const isPhoto = file.type.startsWith('image/');
            if (isPhoto && file.size > PHOTO_LIMIT) return 'photo-too-large';
            if (!isPhoto && file.size > FILE_LIMIT) return 'file-too-large';
            return undefined;
          }}
          onReject={(rejectedFiles) => {
            const first = rejectedFiles[0];
            if (!first) return;
            const why = first.reasons.includes('photo-too-large')
              ? `"${first.file.name}" is a photo over 10 MB.`
              : first.reasons.includes('file-too-large')
                ? `"${first.file.name}" is over 2 GB.`
                : `"${first.file.name}" was not accepted.`;
            patch({ rejected: why });
          }}
          onValueChange={(_value, details) => {
            if (details.added.length > 0) void start(details.added);
          }}
        >
          <FileInputDropzone className="dropzone">
            <CloudUpload className="mb-1.5 size-6" aria-hidden="true" />
            <span className="text-[0.8125rem] font-medium text-ink">Drop a file here</span>
            <span className="text-xs text-ink-soft">
              or <FileInputTrigger>choose one</FileInputTrigger>
            </span>
          </FileInputDropzone>
        </FileInput>

        {rejected ? (
          <p className="callout callout--danger mt-3" role="alert">
            <TriangleAlert aria-hidden="true" />
            <span>{rejected}</span>
          </p>
        ) : null}

        {slots.length > 0 ? (
          <ul className="mt-3 space-y-2" aria-live="polite">
            {slots.map((slot) => {
              const pct =
                slot.size > 0 ? Math.min(100, Math.round((slot.loaded / slot.size) * 100)) : 0;
              const done = slot.phase === 'done';
              const failed = slot.phase === 'failed';
              const copied = copiedId === slot.id;
              const phaseLabel =
                slot.phase === 'storing'
                  ? 'Storing…'
                  : slot.phase === 'done'
                    ? 'Uploaded'
                    : slot.phase === 'failed'
                      ? 'Failed'
                      : `${pct}%`;

              return (
                <li key={slot.id} className="rounded-lg border border-hairline bg-panel-inset p-3">
                  <div className="flex items-center gap-2">
                    {done ? (
                      <Check className="size-3.5 shrink-0 text-success" aria-hidden="true" />
                    ) : failed ? (
                      <TriangleAlert className="size-3.5 shrink-0 text-danger" aria-hidden="true" />
                    ) : (
                      <Loader2
                        className="size-3.5 shrink-0 animate-spin text-brand"
                        aria-hidden="true"
                      />
                    )}
                    <span className="min-w-0 flex-1 truncate text-[0.8125rem] text-ink">
                      {slot.name}
                    </span>
                    <span className="shrink-0 text-xs text-ink-faint tabular">
                      {formatSize(slot.size)}
                    </span>
                  </div>

                  {done || failed ? null : (
                    <Progress
                      className="mt-2"
                      value={pct}
                      label={`${slot.name}: ${phaseLabel}`}
                      tone={slot.phase === 'storing' ? 'success' : 'brand'}
                      hideLabel
                    />
                  )}

                  {failed && slot.error ? (
                    <p className="mt-1.5 text-xs text-danger">{slot.error}</p>
                  ) : null}

                  {done || failed ? null : (
                    <div className="mt-1.5 flex items-center justify-between gap-2">
                      <span className="text-xs text-ink-soft tabular">{phaseLabel}</span>
                      <Button
                        variant="ghost"
                        size="sm"
                        onClick={() => controllers.get(slot.id)?.abort()}
                        aria-label={`Cancel upload of ${slot.name}`}
                      >
                        Cancel
                      </Button>
                    </div>
                  )}

                  {done && slot.result ? (
                    <div className="mt-2">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <a
                          href={slot.result.download_url}
                          target="_blank"
                          rel="noreferrer"
                          className="inline-flex min-w-0 items-center gap-1 text-xs font-medium text-brand hover:underline"
                        >
                          <Link2 className="size-3 shrink-0" aria-hidden="true" />
                          <span className="truncate">{slot.result.download_url}</span>
                        </a>
                        <Button
                          variant="ghost"
                          size="sm"
                          className="ml-auto"
                          icon={copied ? <Check /> : <Copy />}
                          onClick={() => void copyLink(slot)}
                          aria-label={`Copy link for ${slot.name}`}
                        >
                          {copied ? 'Copied' : copyFailed ? 'Copy failed' : 'Copy link'}
                        </Button>
                      </div>
                      {/*
                        Its own line: inline in the flex row it was squeezed
                        against the button and clipped to "…ect the link…".
                      */}
                      {copyFailed && !copied ? (
                        <p className="mt-1 text-xs text-danger" role="alert">
                          Could not reach the clipboard — select the link above and copy it.
                        </p>
                      ) : null}
                    </div>
                  ) : null}
                </li>
              );
            })}
          </ul>
        ) : null}

        <div className="mt-3 flex items-start justify-between gap-3">
          <p className="text-xs leading-relaxed text-ink-faint">
            Anyone with the link can download it. Photos up to 10 MB, other files up to 2 GB.
          </p>
          {slots.length > 0 && !active ? (
            <Button
              variant="ghost"
              size="sm"
              icon={<X />}
              className="shrink-0"
              onClick={() => patch({ slots: [], copiedId: null, copyFailed: false })}
            >
              Clear
            </Button>
          ) : null}
        </div>
      </CollapsiblePanel>
    </Collapsible>
  );
}

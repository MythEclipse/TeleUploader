/**
 * The object browser: the app's main working surface.
 *
 * ## What changed and why
 *
 * The three hand-rolled controls in the toolbar are gone. A `<label>` wrapping a
 * hidden `<input type="file">` cannot be opened by a keyboard user without
 * focus gymnastics, and a native `<select>` cannot show a bucket's object count
 * in the closed state. So:
 *
 *   - picking files is ui-sdk's `FileInput`, which owns the hidden input, the
 *     drop target, the paste target and the announcement of what was accepted;
 *   - switching buckets is ui-sdk's `Select`, which owns the popup, typeahead
 *     and `aria-activedescendant` contract.
 *
 * ## The filter field is not a FileInput
 *
 * It stays a plain input because it is a text field, not a file picker. It
 * keeps the 300 ms debounce: every keystroke would otherwise be a navigation
 * and therefore a query.
 *
 * ## Uploads are still sequential
 *
 * `uploadObject` runs one file at a time, in order, and stops at the first
 * failure. That is deliberate — the notice after it says "files before it were
 * stored", which is only true if they ran in order. Making it parallel would
 * make that sentence a lie and would also multiply the peak memory of a large
 * drop.
 */

import { Debouncer } from '@tanstack/pacer';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { useSelector } from '@tanstack/react-store';
import { Store } from '@tanstack/store';
import {
  createFileInputController,
  FileInput,
  FileInputDropzone,
  FileInputTrigger,
} from '@ui-sdk/react/file-input';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@ui-sdk/react/select';
import { CloudUpload, FolderOpen, Search, Upload, X } from 'lucide-react';
import { Button } from '../components/ui/button';
import { Input } from '../components/ui/input';
import { Progress } from '../components/ui/primitive';
import { api } from './api';
import { ApiError, uploadObject } from './client';
import {
  Breadcrumb,
  ConfirmDialog,
  EmptyState,
  type Notice,
  NoticeBanner,
  ObjectTable,
} from './components';
import { type FileSort, filterFileListing } from './file-listing';
import { mediaPreviewKind, previewSubjectOfObject, stepIndex } from './media-preview';
import { MediaPreviewDialog } from './media-preview-dialog';
import { asPrefix } from './prefix';
import { objectListQuery } from './queries';
import { keys } from './query-keys';
import type { BucketSummary, ObjectSummary } from './types';

export const MAX_KEYS = 200;

interface UploadSlot {
  readonly id: string;
  readonly name: string;
  readonly loaded: number;
  readonly total: number;
  readonly phase: 'transferring' | 'storing' | 'done' | 'failed';
  readonly error: string | null;
}

interface BrowserUiState {
  readonly notice: Notice | null;
  readonly confirming: ObjectSummary | null;
  readonly pendingKey: string | null;
  readonly copiedKey: string | null;
  /**
   * The key being previewed, not the object.
   *
   * A key survives a refetch; a captured `ObjectSummary` would go stale the
   * moment the listing invalidates. It is also what the arrows step through —
   * the dialog's position is an index into the current listing, and storing the
   * index instead would point at the wrong file as soon as a sort or a filter
   * reorders the rows underneath it.
   */
  readonly previewKey: string | null;
  readonly previewFailed: boolean;
  readonly uploads: readonly UploadSlot[];
  readonly searchTerm: string;
  readonly sort: FileSort;
}

const INITIAL_UI: BrowserUiState = {
  notice: null,
  confirming: null,
  pendingKey: null,
  copiedKey: null,
  previewKey: null,
  previewFailed: false,
  uploads: [],
  searchTerm: '',
  sort: 'name',
};

const browserStore = new Store<BrowserUiState>(INITIAL_UI);
let uploadSequence = 0;

const patchUi = (change: Partial<BrowserUiState>): void => {
  browserStore.setState((state) => ({ ...state, ...change }));
};

/**
 * One controller per picker, at module scope.
 *
 * `createFileInputController()` is a plain object, not a hook, so it cannot be
 * created with `useState`/`useRef` — which this repo forbids anyway. Both
 * pickers call `clear()` as soon as they hand their files to the uploader, so
 * the controller never holds a stale selection across a remount.
 */
const toolbarPicker = createFileInputController();
const dropzonePicker = createFileInputController();

export const describeApiError = (error: unknown): string => {
  if (error instanceof ApiError) {
    if (error.status === 503) {
      return (
        'This server has no tenant scope configured (missing_organization_membership), so it ' +
        "cannot serve any bucket. Ask an administrator to check the account's organization " +
        'membership.'
      );
    }
    return error.message;
  }
  if (error instanceof Error) return error.message || 'Request failed';
  return 'Request failed';
};

export interface FileBrowserProps {
  readonly buckets: readonly BucketSummary[];
  readonly bucket: string;
  readonly prefix: string;
  readonly orgSlug: string;
  readonly canWrite: boolean;
  readonly onNavigate: (next: { bucket?: string; prefix?: string }) => void;
}

export function FileBrowser({
  buckets,
  bucket,
  prefix,
  orgSlug,
  canWrite,
  onNavigate,
}: FileBrowserProps): React.JSX.Element {
  const queryClient = useQueryClient();

  const notice = useSelector(browserStore, (state) => state.notice);
  const confirming = useSelector(browserStore, (state) => state.confirming);
  const pendingKey = useSelector(browserStore, (state) => state.pendingKey);
  const copiedKey = useSelector(browserStore, (state) => state.copiedKey);
  const previewKey = useSelector(browserStore, (state) => state.previewKey);
  const previewFailed = useSelector(browserStore, (state) => state.previewFailed);
  const uploads = useSelector(browserStore, (state) => state.uploads);
  const searchTerm = useSelector(browserStore, (state) => state.searchTerm);
  const sort = useSelector(browserStore, (state) => state.sort);

  const listing = useQuery(objectListQuery({ orgSlug }, bucket, prefix, MAX_KEYS));

  const navigateDebounced = new Debouncer(
    (next: string) => {
      if (next === prefix) return;
      patchUi({ searchTerm: '', previewKey: null, previewFailed: false });
      onNavigate({ prefix: next });
    },
    { wait: 300 },
  );

  const invalidateAfterWrite = async (): Promise<void> => {
    await Promise.all([
      queryClient.invalidateQueries({ queryKey: keys.objects(orgSlug, bucket) }),
      queryClient.invalidateQueries({ queryKey: keys.bucketList(orgSlug) }),
      queryClient.invalidateQueries({ queryKey: keys.storageUsage(orgSlug) }),
    ]);
  };

  const deleteMutation = useMutation({
    mutationFn: async (object: ObjectSummary) => {
      patchUi({ pendingKey: object.key });
      await api.deleteObject({ bucket, key: object.key });
      const parent = object.key.includes('/')
        ? object.key.slice(0, object.key.lastIndexOf('/') + 1)
        : '';
      const after = await api.listObjects({
        bucket,
        prefix: parent,
        delimiter: '/',
        maxKeys: MAX_KEYS,
      });
      return { key: object.key, gone: !after.objects.some((o) => o.key === object.key) };
    },
    onSuccess: ({ key, gone }) => {
      patchUi({
        confirming: null,
        pendingKey: null,
        notice: gone
          ? { kind: 'ok', text: `Deleted "${key}".` }
          : { kind: 'error', text: `The server reported success, but "${key}" is still listed.` },
      });
    },
    onError: (error) => {
      patchUi({
        confirming: null,
        pendingKey: null,
        notice: { kind: 'error', text: `Delete failed: ${describeApiError(error)}` },
      });
    },
    onSettled: () => {
      void invalidateAfterWrite();
    },
  });

  const copyLink = async (object: ObjectSummary): Promise<void> => {
    const url = new URL(object.downloadUrl, window.location.origin).toString();
    try {
      await navigator.clipboard.writeText(url);
      patchUi({ copiedKey: object.key, notice: null });
    } catch {
      patchUi({
        copiedKey: null,
        notice: { kind: 'error', text: `Clipboard unavailable. Copy this link manually: ${url}` },
      });
    }
  };

  const uploadFiles = async (files: readonly File[]): Promise<void> => {
    if (files.length === 0) return;
    if (!canWrite) {
      patchUi({ notice: { kind: 'error', text: 'Read-only mode — sign in to upload.' } });
      return;
    }

    const slots: UploadSlot[] = files.map((file) => ({
      id: `upload-${uploadSequence++}`,
      name: file.name,
      loaded: 0,
      total: file.size,
      phase: 'transferring',
      error: null,
    }));
    patchUi({ notice: null, uploads: slots });

    const patchSlot = (id: string, change: Partial<UploadSlot>): void => {
      patchUi({
        uploads: browserStore.state.uploads.map((slot) =>
          slot.id === id ? { ...slot, ...change } : slot,
        ),
      });
    };

    let failed: string | null = null;

    for (const [index, file] of files.entries()) {
      const id = slots[index]?.id;
      if (id === undefined) continue;

      try {
        await uploadObject({
          bucket,
          file,
          key: `${prefix}${file.name}`,
          orgSlug,
          onProgress: (loaded, total) => {
            if (!Number.isFinite(total) || total <= 0) return;
            patchSlot(id, { loaded, total, phase: loaded >= total ? 'storing' : 'transferring' });
          },
        });
        patchSlot(id, { phase: 'done', loaded: file.size, total: file.size, error: null });
      } catch (error) {
        patchSlot(id, { phase: 'failed', error: describeApiError(error) });
        failed = file.name;
        break;
      }
    }

    patchUi({
      uploads: browserStore.state.uploads.filter(
        (slot) => !(slot.phase === 'done' && slot.error === null),
      ),
      notice:
        failed === null
          ? {
              kind: 'ok',
              text: `Uploaded ${files.length} ${files.length === 1 ? 'file' : 'files'} to "${bucket}".`,
            }
          : { kind: 'error', text: `Upload of "${failed}" failed; files before it were stored.` },
    });

    await invalidateAfterWrite();
  };

  const accept = (files: readonly File[]): void => {
    toolbarPicker.clear();
    dropzonePicker.clear();
    void uploadFiles(files);
  };

  const objects = listing.data?.objects ?? [];
  const prefixes = listing.data?.prefixes ?? [];
  const visible = filterFileListing({ objects, prefixes, prefix, search: searchTerm, sort });

  const mayBeTruncated = objects.length + prefixes.length >= MAX_KEYS;
  const hasRows = objects.length > 0 || prefixes.length > 0;
  const hasVisibleRows = visible.objects.length > 0 || visible.prefixes.length > 0;

  /*
    The preview set is the rows the table is showing, filtered to what the
    dialog can actually render. Stepping into a PDF would open a dialog with no
    body, so the arrows walk only the playable files — the same rule that
    decides whether a row gets a Preview button at all.
  */
  const previewable = visible.objects.filter((object) => mediaPreviewKind(object) !== null);
  const previewIndex =
    previewKey === null ? -1 : previewable.findIndex((o) => o.key === previewKey);
  const previewing = previewIndex === -1 ? null : (previewable[previewIndex] ?? null);
  const previewKind = previewing ? mediaPreviewKind(previewing) : null;
  const stepPreview = (delta: number): void => {
    const next = previewable[stepIndex(previewIndex, delta, previewable.length)];
    patchUi({ previewKey: next?.key ?? null, previewFailed: false });
  };

  return (
    <section aria-labelledby="files-heading">
      <h2 id="files-heading" className="sr-only">
        Files in {bucket}
      </h2>

      {notice ? <NoticeBanner notice={notice} onDismiss={() => patchUi({ notice: null })} /> : null}

      {listing.isError ? (
        <div className="callout callout--danger mb-4" role="alert">
          <span className="min-w-0 flex-1">{describeApiError(listing.error)}</span>
          <Button
            size="sm"
            variant="ghost"
            disabled={listing.isFetching}
            onClick={() => void listing.refetch()}
          >
            {listing.isFetching ? 'Retrying…' : 'Try again'}
          </Button>
        </div>
      ) : null}

      <div className="mb-4 flex flex-wrap items-center gap-2">
        <div className="relative min-w-0 flex-1 basis-56">
          <Search
            className="pointer-events-none absolute left-2.5 top-1/2 z-1 size-4 -translate-y-1/2 text-ink-faint"
            aria-hidden="true"
          />
          <Input
            type="text"
            key={prefix}
            defaultValue={prefix}
            spellCheck={false}
            autoComplete="off"
            placeholder="Go to folder, e.g. images/2026/"
            aria-label="Go to folder by object key prefix"
            onValueChange={(next) => {
              navigateDebounced.maybeExecute(asPrefix(next));
            }}
            className="pl-8.5"
          />
          {prefix ? (
            <button
              type="button"
              aria-label="Clear prefix filter"
              onClick={() => {
                navigateDebounced.cancel();
                patchUi({ searchTerm: '', previewKey: null, previewFailed: false });
                onNavigate({ prefix: '' });
              }}
              className="absolute right-1.5 top-1/2 z-1 -translate-y-1/2 rounded p-1 text-ink-faint transition-colors hover:bg-panel-hover hover:text-ink"
            >
              <X className="size-3.5" aria-hidden="true" />
            </button>
          ) : null}
        </div>

        {/*
          A bucket selector, not a "switch to another bucket" menu. Listing only
          the OTHER buckets meant the closed control showed a placeholder, so the
          page never said which bucket the listing below belonged to — the one
          thing a file browser has to state. It now shows the current bucket and
          offers all of them, including this one.
        */}
        {buckets.length > 0 ? (
          <Select
            value={bucket}
            items={buckets.map((candidate) => ({
              value: candidate.name,
              label: `${candidate.name} (${candidate.objectCount})`,
            }))}
            onValueChange={(next) => {
              if (!next || next === bucket) return;
              navigateDebounced.cancel();
              patchUi({ searchTerm: '', previewKey: null, previewFailed: false });
              onNavigate({ bucket: next, prefix: '' });
            }}
          >
            <SelectTrigger aria-label="Bucket" className="w-52">
              <SelectValue />
            </SelectTrigger>
            <SelectContent className="popup-surface">
              {buckets.map((candidate) => (
                <SelectItem key={candidate.id} value={candidate.name} className="popup-item">
                  {candidate.name}
                  <span className="ml-auto pl-3 text-xs text-ink-faint tabular">
                    {candidate.objectCount}
                  </span>
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        ) : null}

        {canWrite ? (
          <FileInput
            multiple
            controller={toolbarPicker}
            /*
              `w-auto`, because web.css gives the file-input root
              `width: 100%; max-width: 24rem`. That is right for a drop zone
              stacked in a form and wrong here: the root wraps nothing but the
              trigger, so the Upload button stretched to 384px of empty blue.
            */
            className="w-auto"
            onValueChange={(_value, details) => {
              if (details.added.length > 0) accept(details.added);
            }}
          >
            <FileInputTrigger render={<Button icon={<Upload />} />}>Upload</FileInputTrigger>
          </FileInput>
        ) : null}
      </div>

      <Breadcrumb
        bucket={bucket}
        prefix={prefix}
        onNavigate={(next) => {
          navigateDebounced.cancel();
          patchUi({ searchTerm: '', previewKey: null, previewFailed: false });
          onNavigate({ prefix: next });
        }}
      />

      <div className="mb-3 flex flex-wrap items-center gap-2">
        <div className="relative min-w-0 flex-1 basis-52">
          <Search
            className="pointer-events-none absolute left-2.5 top-1/2 z-1 size-4 -translate-y-1/2 text-ink-faint"
            aria-hidden="true"
          />
          <Input
            type="search"
            value={searchTerm}
            placeholder="Search this folder…"
            aria-label="Search files and folders in this folder"
            /*
              The search narrows the set the preview arrows step through, so a
              preview left open would point into a set that no longer contains
              it — and then reappear when the term is cleared. Closing it here
              keeps the dialog and the table describing the same list.
            */
            onValueChange={(next) =>
              patchUi({ searchTerm: next, previewKey: null, previewFailed: false })
            }
            className="pl-8.5 pr-8"
          />
          {searchTerm ? (
            <button
              type="button"
              aria-label="Clear file search"
              onClick={() => patchUi({ searchTerm: '' })}
              className="absolute right-1.5 top-1/2 z-1 -translate-y-1/2 rounded p-1 text-ink-faint transition-colors hover:bg-panel-hover hover:text-ink"
            >
              <X className="size-3.5" aria-hidden="true" />
            </button>
          ) : null}
        </div>

        <Select
          value={sort}
          items={[
            { value: 'name', label: 'Name (A–Z)' },
            { value: 'modified', label: 'Recently modified' },
            { value: 'size', label: 'Largest first' },
          ]}
          onValueChange={(next) => {
            if (next === 'name' || next === 'modified' || next === 'size') {
              patchUi({ sort: next });
            }
          }}
        >
          <SelectTrigger aria-label="Sort files" className="w-48">
            <SelectValue />
          </SelectTrigger>
          <SelectContent className="popup-surface">
            <SelectItem value="name" className="popup-item">
              Name (A–Z)
            </SelectItem>
            <SelectItem value="modified" className="popup-item">
              Recently modified
            </SelectItem>
            <SelectItem value="size" className="popup-item">
              Largest first
            </SelectItem>
          </SelectContent>
        </Select>

        <p className="basis-full text-xs text-ink-soft sm:basis-auto sm:ml-auto" aria-live="polite">
          {searchTerm
            ? `${visible.objects.length + visible.prefixes.length} of ${objects.length + prefixes.length} items`
            : `${objects.length + prefixes.length} items`}
          {listing.isFetching && hasRows ? ' · Updating…' : ''}
        </p>
      </div>

      {mayBeTruncated ? (
        <div className="callout callout--warning mb-4">
          <span>
            Showing the first {MAX_KEYS} entries of <strong>{bucket}</strong>
            {prefix ? ` under ${prefix}` : ''}. The API offers no usable continuation token, so
            entries beyond this page are not reachable from here.
          </span>
        </div>
      ) : null}

      {listing.isPending && !hasRows ? <ListingSkeleton /> : null}

      {!hasRows && !listing.isPending && !listing.isError ? (
        <div className="panel">
          <EmptyState
            icon={<FolderOpen className="size-5" />}
            title={prefix ? 'This folder is empty' : 'This bucket is empty'}
            /*
              Says where the drop target actually is. "Drop files anywhere on
              this panel" was a promise the FileInput does not keep: it accepts a
              drop on the dropzone at the bottom of the listing, not on this card.
            */
            description={
              canWrite
                ? 'Use the drop area below, or the Upload button above, to add files.'
                : 'No objects here yet. Uploads require a writable session.'
            }
          />
        </div>
      ) : null}

      {hasRows && hasVisibleRows ? (
        <ObjectTable
          objects={visible.objects}
          prefixes={visible.prefixes}
          prefix={prefix}
          bucket={bucket}
          canWrite={canWrite}
          pendingKey={pendingKey}
          copiedKey={copiedKey}
          onPreview={(object) => patchUi({ previewKey: object.key, previewFailed: false })}
          onEnterPrefix={(next) => {
            navigateDebounced.cancel();
            patchUi({ searchTerm: '', previewKey: null, previewFailed: false });
            onNavigate({ prefix: next });
          }}
          onDelete={(object) => patchUi({ confirming: object })}
          onCopyLink={(object) => void copyLink(object)}
          downloadHref={(object) => downloadUrlOf(bucket, object.key, orgSlug)}
        />
      ) : null}

      {hasRows && !hasVisibleRows ? (
        <div className="panel">
          <EmptyState
            icon={<Search className="size-5" />}
            title="No matching files or folders"
            description={`Nothing in this folder matches “${searchTerm.trim()}”.`}
            action={
              <Button size="sm" variant="secondary" onClick={() => patchUi({ searchTerm: '' })}>
                Clear search
              </Button>
            }
          />
        </div>
      ) : null}

      {canWrite ? (
        <FileInput
          multiple
          controller={dropzonePicker}
          /*
            Full width, overriding web.css's `width: 100%; max-width: 24rem`.
            24rem is the right measure for a picker stacked in a form; at the
            bottom of a full-width listing it left a 384px box floating in the
            left margin, reading as a stray element rather than the page's drop
            target.
          */
          className="mt-4 w-full max-w-none"
          onValueChange={(_value, details) => {
            if (details.added.length > 0) accept(details.added);
          }}
        >
          <FileInputDropzone className="dropzone">
            <CloudUpload className="mb-1.5 size-6" aria-hidden="true" />
            <span className="text-[0.8125rem] font-medium text-ink">Drop files to upload</span>
            <span className="text-xs text-ink-soft">
              or <FileInputTrigger>browse</FileInputTrigger>
              {prefix ? ` — saved under ${prefix}` : ''}
            </span>
          </FileInputDropzone>
        </FileInput>
      ) : null}

      {previewing && previewKind ? (
        <MediaPreviewDialog
          subject={previewSubjectOfObject(
            previewing,
            downloadUrlOf(bucket, previewing.key, orgSlug),
          )}
          kind={previewKind}
          position={{ index: Math.max(previewIndex, 0), total: previewable.length }}
          failed={previewFailed}
          onError={() => patchUi({ previewFailed: true })}
          onPrevious={() => stepPreview(-1)}
          onNext={() => stepPreview(1)}
          onClose={() => patchUi({ previewKey: null, previewFailed: false })}
        />
      ) : null}

      <UploadPanel slots={uploads} onDismiss={() => patchUi({ uploads: [] })} />

      {confirming ? (
        <ConfirmDialog
          title="Delete object"
          description="This cannot be undone."
          confirmLabel="Delete"
          busy={pendingKey === confirming.key}
          onCancel={() => patchUi({ confirming: null })}
          onConfirm={() => deleteMutation.mutate(confirming)}
        >
          <p className="text-ink">
            Delete <strong className="font-semibold">{confirming.key}</strong>?
          </p>
          <p className="mt-2 text-[0.8125rem] text-ink-soft">
            The API returns <code className="code-chip">{'{"success":true}'}</code> whether or not
            anything was removed, so this dialog reports success only after re-listing the prefix
            and confirming the key is gone.
          </p>
        </ConfirmDialog>
      ) : null}
    </section>
  );
}

const downloadUrlOf = (bucket: string, key: string, orgSlug: string): string => {
  const encoded = key.split('/').map(encodeURIComponent).join('/');
  const url = new URL(
    `/api/v1/buckets/${encodeURIComponent(bucket)}/download/${encoded}`,
    window.location.origin,
  );
  url.searchParams.set('org', orgSlug);
  return url.toString();
};

/** The shape of the table, so the panel does not jump when rows arrive. */
function ListingSkeleton(): React.JSX.Element {
  return (
    <div className="panel space-y-2 p-3" aria-hidden="true">
      {[0, 1, 2, 3].map((row) => (
        <div key={row} className="flex items-center gap-3 px-1 py-2">
          <div className="skeleton size-8 rounded-lg" />
          <div className="skeleton h-3 w-1/3" />
          <div className="skeleton ml-auto h-3 w-16" />
        </div>
      ))}
    </div>
  );
}

function UploadPanel({
  slots,
  onDismiss,
}: {
  slots: readonly UploadSlot[];
  onDismiss: () => void;
}): React.JSX.Element | null {
  if (slots.length === 0) return null;

  return (
    <section className="panel mt-4 overflow-hidden" aria-live="polite" aria-label="Upload progress">
      <div className="panel-head">
        <h3 className="panel-title">Uploading</h3>
        <Button variant="ghost" size="sm" onClick={onDismiss}>
          Dismiss
        </Button>
      </div>
      <ul className="divide-y divide-hairline">
        {slots.map((slot) => {
          const pct =
            slot.total > 0 ? Math.min(100, Math.round((slot.loaded / slot.total) * 100)) : 0;
          const label =
            slot.phase === 'storing'
              ? 'Storing…'
              : slot.phase === 'done'
                ? 'Stored'
                : slot.phase === 'failed'
                  ? 'Failed'
                  : `${pct}%`;
          const tone =
            slot.phase === 'failed' ? 'danger' : slot.phase === 'done' ? 'success' : 'brand';

          return (
            <li key={slot.id} className="px-4 py-2.5">
              <div className="mb-1.5 flex items-center gap-3">
                <span className="min-w-0 flex-1 truncate text-[0.8125rem] text-ink">
                  {slot.name}
                </span>
                <span
                  className={`shrink-0 text-xs tabular ${
                    slot.phase === 'failed' ? 'text-danger' : 'text-ink-soft'
                  }`}
                >
                  {label}
                </span>
              </div>
              <Progress value={pct} label={`${slot.name}: ${label}`} tone={tone} hideLabel />
              {slot.error ? <p className="mt-1.5 text-xs text-danger">{slot.error}</p> : null}
            </li>
          );
        })}
      </ul>
    </section>
  );
}

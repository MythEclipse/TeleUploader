/**
 * The public file listing, with preview.
 *
 * ## Why this is its own module
 *
 * The route that renders it (`routes/index.tsx`) also owns the hero, the quick
 * upload form and the sign-in call to action. The listing is the one part with
 * state, and a route component that holds state is a route component that
 * re-renders the hero on every step of the preview. Splitting it also keeps the
 * table's markup next to the dialog that the table opens.
 *
 * ## The index, not the file, is the state
 *
 * A public listing is one page of a cursor-paginated set, so there is no key to
 * anchor on the way a bucket has one. The index into the current page is what
 * the arrows step, and `files[index]` is resolved on every render — so a
 * refetch that reorders the page cannot leave the dialog pointing at a file
 * that is no longer there.
 */

import { useStore } from '@tanstack/react-store';
import { Store } from '@tanstack/store';
import { Copy, Download, Eye } from 'lucide-react';
import { lazy, Suspense } from 'react';
import { PixelArtwork } from '../components/brand-mark';
import { Button } from '../components/ui/button';
import {
  Table,
  TableBody,
  TableCaption,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  TableWrap,
} from '../components/ui/table';
import { EmptyState, FileTypeIcon } from './components';
import { formatDate, formatMime, formatSize } from './format';
import { previewSubjectOfPublicFile, publicFilePreviewKind, stepIndex } from './media-preview';
import type { PublicFile } from './types';

/*
  The preview dialog is fetched on the first click, not with the page.

  It is the largest thing this page pulls in — the ui-sdk dialog primitive plus the sheet
  presentation, 40 kB raw / 14.5 kB gzipped — and the overwhelming majority of visits to the
  landing page never open it: they browse the list or upload something. Importing it
  statically put all of that in `Home`'s critical path for a feature behind a click, so the
  first paint of the file list paid for a dialog nobody had asked to see.

  The fallback is `null` rather than a spinner: the chunk is small and arrives well inside the
  time it takes to notice, and a spinner that appears for two frames is worse than a beat of
  nothing.
*/
const MediaPreviewDialog = lazy(() =>
  import('./media-preview-dialog').then((module) => ({ default: module.MediaPreviewDialog })),
);

interface PublicFileUiState {
  /** Index into `files`, or `null` when the dialog is closed. */
  readonly previewIndex: number | null;
  readonly previewFailed: boolean;
}

const publicFileStore = new Store<PublicFileUiState>({ previewIndex: null, previewFailed: false });

const patchPublicFileUi = (change: Partial<PublicFileUiState>): void => {
  publicFileStore.setState((state) => ({ ...state, ...change }));
};

export interface PublicFileTableProps {
  readonly files: readonly PublicFile[];
}

/*
  There is no `loading` state: the rows are a page prop, so the server has already read them
  by the time this renders. The skeleton this component used to show existed only because the
  SPA fetched the list after mount.
*/
export function PublicFileTable({ files }: PublicFileTableProps): React.JSX.Element {
  const previewIndex = useStore(publicFileStore, (state) => state.previewIndex);
  const previewFailed = useStore(publicFileStore, (state) => state.previewFailed);

  /*
    Only playable files are steppable. A PDF in the middle of the page would
    otherwise be a step that opens an empty dialog, and the row itself has no
    Preview button for the same reason.
  */
  const previewable = files.filter((file) => publicFilePreviewKind(file) !== null);
  const current = previewIndex === null ? null : (files[previewIndex] ?? null);
  const currentKind = current ? publicFilePreviewKind(current) : null;
  const currentPreviewableIndex = current === null ? -1 : previewable.indexOf(current);

  const step = (delta: number): void => {
    const next = previewable[stepIndex(currentPreviewableIndex, delta, previewable.length)];
    if (!next) return;
    patchPublicFileUi({ previewIndex: files.indexOf(next), previewFailed: false });
  };

  if (files.length === 0) {
    return (
      <div className="panel">
        <EmptyState
          artwork={<PixelArtwork kind="empty-vault" alt="" decorative size={88} />}
          title="No public files yet"
          description="Nothing has been shared publicly on this deployment."
        />
      </div>
    );
  }

  return (
    <>
      <TableWrap>
        <Table>
          <TableCaption>Publicly shared files</TableCaption>
          <TableHeader>
            <TableRow>
              {/*
                Widths are declared, not left to the browser. With every cell
                auto-sized the name column — the one that actually needs the
                room — collapsed to its smallest truncated width while Size and
                Shared took 200px+ each for four characters. `w-full` on the name
                plus `w-px` on the rest gives the name every spare pixel and
                shrinks the others to their content.
              */}
              <TableHead className="w-full">Name</TableHead>
              <TableHead className="w-px text-right">Size</TableHead>
              <TableHead className="hidden w-px sm:table-cell">Type</TableHead>
              <TableHead className="hidden w-px sm:table-cell">Shared</TableHead>
              <TableHead className="w-px text-right">
                <span className="sr-only">Actions</span>
              </TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {files.map((file, index) => {
              const previewKind = publicFilePreviewKind(file);
              return (
                <TableRow key={file.publicId}>
                  <TableCell className="max-w-0">
                    <div className="flex items-center gap-3">
                      {/*
                        Hidden below `sm`. At 390px the 32px tile plus its gap came out of
                        the one column that needs the room, and the measured result was
                        "screensh…" for a file whose full name is the only way to tell it
                        from its neighbour. The icon is a scanning aid, not information, so
                        it is the first thing to go when width is scarce.
                      */}
                      <FileTypeIcon
                        mimeType={file.mimeType ?? 'application/octet-stream'}
                        className="hidden sm:flex"
                      />
                      {previewKind ? (
                        /*
                          The name IS the preview affordance for a playable
                          file: a row that can be opened should be openable by
                          clicking what it is called, not only by a small glyph
                          in the actions column.
                        */
                        <button
                          type="button"
                          className="min-w-0 truncate text-left font-medium text-ink hover:text-brand hover:underline"
                          title={`Preview ${file.name}`}
                          onClick={() =>
                            patchPublicFileUi({ previewIndex: index, previewFailed: false })
                          }
                        >
                          {file.name}
                        </button>
                      ) : (
                        <span className="truncate font-medium text-ink" title={file.name}>
                          {file.name}
                        </span>
                      )}
                    </div>
                  </TableCell>
                  <TableCell className="tabular whitespace-nowrap text-right text-ink-soft">
                    {formatSize(file.sizeBytes)}
                  </TableCell>
                  <TableCell className="hidden whitespace-nowrap text-ink-soft sm:table-cell">
                    {/*
                      The MIME type, NOT `file_type`.
                      `file_type` is the Telegram send classification
                      (`document`, `photo`, `video`, …) and it is `document`
                      for almost every upload now that GIFs and images are
                      deliberately sent as documents so Telegram stops
                      re-encoding them. Showing it here made every row read
                      "document", which tells the user nothing. The MIME type
                      is what actually distinguishes a GIF from a PDF.
                    */}
                    {formatMime(file.mimeType)}
                  </TableCell>
                  <TableCell className="hidden whitespace-nowrap text-ink-soft sm:table-cell">
                    {formatDate(file.createdAt)}
                  </TableCell>
                  <TableCell>
                    {/*
                      One action on a phone, three on a wider screen.

                      Copy-link and download both open the same URL, so at 390px they were
                      two 28px targets for one outcome, squeezed against the right edge and
                      taking the width the filename needed. Below `sm` only Download is
                      shown; the copy affordance returns with the room for it.
                    */}
                    <div className="flex items-center justify-end gap-0.5">
                      {previewKind ? (
                        <Button
                          variant="ghost"
                          size="iconSm"
                          onClick={() =>
                            patchPublicFileUi({ previewIndex: index, previewFailed: false })
                          }
                          aria-label={`Preview ${file.name}`}
                          title="Preview"
                          icon={<Eye />}
                        />
                      ) : null}
                      <Button
                        variant="ghost"
                        size="iconSm"
                        className="hidden sm:inline-flex"
                        onClick={() => {
                          void navigator.clipboard.writeText(file.downloadUrl);
                        }}
                        aria-label={`Copy link for ${file.name}`}
                        title="Copy direct link"
                        icon={<Copy />}
                      />
                      <Button
                        variant="ghost"
                        size="iconSm"
                        render={
                          <a
                            href={file.downloadUrl}
                            target="_blank"
                            rel="noreferrer"
                            download={file.name}
                          />
                        }
                        aria-label={`Download ${file.name}`}
                        title="Download"
                        icon={<Download />}
                      />
                    </div>
                  </TableCell>
                </TableRow>
              );
            })}
          </TableBody>
        </Table>
      </TableWrap>

      {current && currentKind ? (
        <Suspense fallback={null}>
          <MediaPreviewDialog
            subject={previewSubjectOfPublicFile(current)}
            kind={currentKind}
            position={{
              index: Math.max(currentPreviewableIndex, 0),
              total: previewable.length,
            }}
            failed={previewFailed}
            onError={() => patchPublicFileUi({ previewFailed: true })}
            onPrevious={() => step(-1)}
            onNext={() => step(1)}
            onClose={() => patchPublicFileUi({ previewIndex: null, previewFailed: false })}
          />
        </Suspense>
      ) : null}
    </>
  );
}

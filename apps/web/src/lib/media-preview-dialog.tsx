// biome-ignore-all lint/a11y/useMediaCaption: Uploaded files do not include generated caption or transcript tracks.
/**
 * The media preview: one dialog for every surface that shows a file.
 *
 * ## Why it takes a `PreviewSubject` and not an `ObjectSummary`
 *
 * Two listings open this dialog — a bucket object (`ObjectSummary`) and a
 * public file (`PublicFileItem`). They differ only in field names, so the
 * mapping happens in `media-preview.ts` and this component stays unaware of
 * which surface it is serving. A second copy for the public page would be the
 * same 100 lines with a different type and would drift.
 *
 * ## Stepping is the caller's state, not a hook here
 *
 * This repo forbids React hooks, so the dialog cannot own "which file am I on".
 * It renders the arrows it is given and reports intent; the caller keeps the
 * index in its store and hands back a new subject. `position` is what makes the
 * arrows legible ("3 of 50") instead of two unexplained chevrons.
 */

import {
  Dialog,
  DialogBackdrop,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogTitle,
} from '@ui-sdk/react/dialog';
import { ChevronLeft, ChevronRight, Download, FileAudio } from 'lucide-react';
import { Button } from '../components/ui/button';
import { formatDate, formatSize } from './format';
import type { MediaPreviewKind, PreviewSubject } from './media-preview';

export interface MediaPreviewDialogProps {
  readonly subject: PreviewSubject;
  readonly kind: MediaPreviewKind;
  readonly failed: boolean;
  /** How many files the arrows step through. `0` hides them. */
  readonly position: { readonly index: number; readonly total: number };
  readonly onError: () => void;
  readonly onPrevious: () => void;
  readonly onNext: () => void;
  readonly onClose: () => void;
}

export function MediaPreviewDialog({
  subject,
  kind,
  failed,
  position,
  onError,
  onPrevious,
  onNext,
  onClose,
}: MediaPreviewDialogProps): React.JSX.Element {
  const modifiedDate = formatDate(subject.modifiedAt);
  const stepable = position.total > 1;

  return (
    <Dialog open onOpenChange={(open) => (open ? undefined : onClose())} presentation="auto">
      <DialogBackdrop />
      <DialogContent
        className="dialog-surface media-preview-dialog"
        /*
          Arrow keys step only while focus is not inside a media element or a
          button: a focused `<video>` uses left/right to seek, and a focused
          button uses them to move between the dialog's own controls. Swallowing
          either would make the player unusable to the keyboard.
        */
        onKeyDown={(event) => {
          if (!stepable) return;
          const target = event.target as HTMLElement | null;
          if (target?.closest('video, audio, input, textarea, select, a')) return;
          if (event.key === 'ArrowLeft') {
            event.preventDefault();
            onPrevious();
          } else if (event.key === 'ArrowRight') {
            event.preventDefault();
            onNext();
          }
        }}
      >
        <div className="media-preview-header">
          <div className="media-preview-heading">
            <DialogTitle className="dialog-title media-preview-title" title={subject.fileName}>
              {subject.fileName}
            </DialogTitle>
            <DialogDescription className="dialog-description media-preview-description">
              {formatSize(subject.sizeBytes)}
              {modifiedDate ? ` · ${modifiedDate}` : ''}
              {stepable ? ` · ${position.index + 1} of ${position.total}` : ''}
            </DialogDescription>
          </div>

          {stepable ? (
            <div className="media-preview-steps">
              <Button
                variant="ghost"
                size="iconSm"
                onClick={onPrevious}
                aria-label="Previous file"
                title="Previous file"
                icon={<ChevronLeft />}
              />
              <Button
                variant="ghost"
                size="iconSm"
                onClick={onNext}
                aria-label="Next file"
                title="Next file"
                icon={<ChevronRight />}
              />
            </div>
          ) : null}
        </div>

        {/*
          `key` on the stage is what makes a step actually reload: React reuses
          the `<img>`/`<video>` element across a src change, and a reused media
          element keeps the previous file's buffered frames and playback
          position. Remounting per source drops both.
        */}
        <div className="media-preview-stage" key={subject.src}>
          {kind === 'image' ? (
            <img
              className="media-preview-image"
              src={subject.src}
              alt={subject.fileName}
              decoding="async"
              referrerPolicy="no-referrer"
              onError={onError}
            />
          ) : kind === 'video' ? (
            <video
              className="media-preview-video"
              src={subject.src}
              controls
              playsInline
              preload="metadata"
              title={subject.fileName}
              onError={onError}
            >
              Your browser cannot play this video.
            </video>
          ) : (
            <div className="media-preview-audio">
              <FileAudio className="mb-4 size-8 text-brand" aria-hidden="true" />
              <p className="mb-4 break-all text-sm font-medium text-ink">{subject.fileName}</p>
              <audio
                className="w-full"
                src={subject.src}
                controls
                preload="metadata"
                onError={onError}
              >
                Your browser cannot play this audio.
              </audio>
            </div>
          )}
        </div>

        {kind !== 'image' ? (
          <p className="media-preview-note">
            Captions or transcripts are not included with this file.
          </p>
        ) : null}

        {failed ? (
          <p className="mx-4 mb-3 text-sm text-danger" role="alert">
            Preview could not be loaded. You can still download the file.
          </p>
        ) : null}

        <div className="dialog-actions">
          <DialogClose render={<Button variant="ghost" size="sm" />}>Close preview</DialogClose>
          <Button
            variant="primary"
            size="sm"
            icon={<Download />}
            render={<a href={subject.downloadHref} download={subject.fileName} />}
          >
            Download
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  );
}

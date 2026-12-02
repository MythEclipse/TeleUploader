// biome-ignore-all lint/a11y/useMediaCaption: Uploaded files do not include generated caption or transcript tracks.
import {
  Dialog,
  DialogBackdrop,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogTitle,
} from '@ui-sdk/react/dialog';
import { Download, FileAudio } from 'lucide-react';
import { Button } from '../components/ui/button';
import { formatDate, formatSize } from './format';
import type { MediaPreviewKind } from './media-preview';
import type { ObjectSummary } from './types';

export function MediaPreviewDialog({
  object,
  kind,
  downloadHref,
  failed,
  onError,
  onClose,
}: {
  object: ObjectSummary;
  kind: MediaPreviewKind;
  downloadHref: string;
  failed: boolean;
  onError: () => void;
  onClose: () => void;
}): React.JSX.Element {
  const modifiedDate = formatDate(object.lastModified);

  return (
    <Dialog open onOpenChange={(open) => (open ? undefined : onClose())} presentation="auto">
      <DialogBackdrop />
      <DialogContent className="dialog-surface media-preview-dialog">
        <div className="media-preview-header">
          <DialogTitle className="dialog-title media-preview-title" title={object.fileName}>
            {object.fileName}
          </DialogTitle>
          <DialogDescription className="dialog-description media-preview-description">
            {formatSize(object.sizeBytes)}
            {modifiedDate ? ` · Modified ${modifiedDate}` : ''}
          </DialogDescription>
        </div>

        <div className="media-preview-stage">
          {kind === 'image' ? (
            <img
              className="media-preview-image"
              src={object.downloadUrl}
              alt={object.fileName}
              decoding="async"
              referrerPolicy="no-referrer"
              onError={onError}
            />
          ) : kind === 'video' ? (
            <video
              className="media-preview-video"
              src={object.downloadUrl}
              controls
              playsInline
              preload="metadata"
              title={object.fileName}
              onError={onError}
            >
              Your browser cannot play this video.
            </video>
          ) : (
            <div className="media-preview-audio">
              <FileAudio className="mb-4 size-8 text-brand" aria-hidden="true" />
              <p className="mb-4 break-all text-sm font-medium text-ink">{object.fileName}</p>
              <audio
                className="w-full"
                src={object.downloadUrl}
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
            render={<a href={downloadHref} download={object.fileName} />}
          >
            Download
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  );
}

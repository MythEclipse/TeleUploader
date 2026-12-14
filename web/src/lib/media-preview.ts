import type { ObjectSummary, PublicFileItem } from './types';

export type MediaPreviewKind = 'image' | 'video' | 'audio';

/**
 * What the preview dialog needs, from either listing shape.
 *
 * The public listing (`PublicFileItem`, snake_case) and a bucket object
 * (`ObjectSummary`, camelCase) describe the same thing in two vocabularies.
 * Mapping both onto this one shape is what lets a single dialog serve both
 * surfaces instead of two dialogs that drift apart.
 */
export interface PreviewSubject {
  readonly fileName: string;
  readonly fileType: string;
  readonly mimeType: string;
  readonly sizeBytes: number;
  /** ISO-8601, or `null` when the source has no timestamp. */
  readonly modifiedAt: string | null;
  /** The URL the media element plays or shows. */
  readonly src: string;
  /** The URL the Download button points at. */
  readonly downloadHref: string;
}

const VIDEO_EXTENSIONS = new Set(['mp4', 'm4v', 'mov', 'webm', 'ogv', 'mkv']);
const IMAGE_EXTENSIONS = new Set(['avif', 'bmp', 'gif', 'jpeg', 'jpg', 'png', 'svg', 'webp']);
const AUDIO_EXTENSIONS = new Set(['aac', 'flac', 'm4a', 'mp3', 'oga', 'ogg', 'opus', 'wav']);

export function mediaPreviewKind(
  object: Pick<ObjectSummary, 'fileName' | 'fileType' | 'mimeType'>,
): MediaPreviewKind | null {
  const mime = object.mimeType.toLowerCase();
  const extension = object.fileName.split('.').at(-1)?.toLowerCase() ?? '';

  // Telegram serves animations as MP4 in some cases, even when their stored MIME is image/gif.
  if (
    object.fileType === 'animation' ||
    object.fileType === 'video' ||
    object.fileType === 'video_note' ||
    mime.startsWith('video/') ||
    VIDEO_EXTENSIONS.has(extension)
  ) {
    return 'video';
  }
  if (
    object.fileType === 'photo' ||
    object.fileType === 'sticker' ||
    mime.startsWith('image/') ||
    IMAGE_EXTENSIONS.has(extension)
  ) {
    return 'image';
  }
  if (
    object.fileType === 'audio' ||
    object.fileType === 'voice' ||
    mime.startsWith('audio/') ||
    AUDIO_EXTENSIONS.has(extension)
  ) {
    return 'audio';
  }
  return null;
}

/** One bucket object, as the preview dialog wants it. */
export const previewSubjectOfObject = (
  object: ObjectSummary,
  downloadHref: string,
): PreviewSubject => ({
  fileName: object.fileName,
  fileType: object.fileType,
  mimeType: object.mimeType,
  sizeBytes: object.sizeBytes,
  modifiedAt: object.lastModified,
  src: object.downloadUrl,
  downloadHref,
});

/**
 * One public file, as the preview dialog wants it.
 *
 * `created_at` stands in for "modified": a public file is written once and
 * never edited, so the upload time is the only timestamp it has.
 */
export const previewSubjectOfPublicFile = (file: PublicFileItem): PreviewSubject => ({
  fileName: file.file_name,
  fileType: file.file_type,
  mimeType: file.mime_type,
  sizeBytes: file.size_bytes,
  modifiedAt: file.created_at,
  src: file.download_url,
  downloadHref: file.download_url,
});

/** The kind of preview a public file supports. */
export const publicFilePreviewKind = (file: PublicFileItem): MediaPreviewKind | null =>
  mediaPreviewKind({
    fileName: file.file_name,
    fileType: file.file_type,
    mimeType: file.mime_type,
  });

/**
 * Moves `current` by `delta` through `total` entries, wrapping at both ends.
 *
 * Wrapping rather than stopping at the edges: the arrows are the only way to
 * move through the set from inside the dialog, and a disabled arrow at the last
 * item reads as "there is nothing more" when there is — it is just behind you.
 */
export const stepIndex = (current: number, delta: number, total: number): number => {
  if (total <= 0) return 0;
  return (((current + delta) % total) + total) % total;
};

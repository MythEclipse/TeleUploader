import type { ObjectSummary, PublicFile } from './types';

export type MediaPreviewKind = 'image' | 'video' | 'audio';

/**
 * What the preview dialog needs, from either listing shape.
 *
 * The public listing (`PublicFile`) and a bucket object (`ObjectSummary`) describe the same
 * thing in slightly different terms — a public file carries its own download URL, an object
 * derives one from its key. Mapping both onto this one shape is what lets a single dialog
 * serve both surfaces instead of two dialogs that drift apart.
 */
export interface PreviewSubject {
    readonly fileName: string;
    readonly mimeType: string | null;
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

/** The extension of a name, lowercased, or the empty string when it has none. */
const extensionOf = (name: string): string => name.split('.').at(-1)?.toLowerCase() ?? '';

/**
 * Which media element, if any, can show this file.
 *
 * The extension is checked alongside the MIME type because a Telegram-backed object often
 * arrives with `application/octet-stream`: the stored content type is whatever the client
 * declared at upload, and a browser's `<video>` needs a real type to play. A recognized
 * extension is the more reliable signal, so it is accepted on its own.
 */
export function mediaPreviewKind(subject: {
    fileName: string;
    mimeType: string | null;
}): MediaPreviewKind | null {
    const mime = (subject.mimeType ?? '').toLowerCase();
    const extension = extensionOf(subject.fileName);

    if (mime.startsWith('video/') || VIDEO_EXTENSIONS.has(extension)) return 'video';
    if (mime.startsWith('image/') || IMAGE_EXTENSIONS.has(extension)) return 'image';
    if (mime.startsWith('audio/') || AUDIO_EXTENSIONS.has(extension)) return 'audio';

    return null;
}

/** One bucket object, as the preview dialog wants it. */
export const previewSubjectOfObject = (
    object: ObjectSummary,
    downloadHref: string,
): PreviewSubject => ({
    fileName: object.name ?? object.key.split('/').at(-1) ?? object.key,
    mimeType: object.mimeType,
    sizeBytes: object.sizeBytes,
    modifiedAt: object.createdAt,
    src: downloadHref,
    downloadHref,
});

/**
 * One public file, as the preview dialog wants it.
 *
 * `createdAt` stands in for "modified": a public file is written once and never edited, so
 * the upload time is the only timestamp it has.
 */
export const previewSubjectOfPublicFile = (file: PublicFile): PreviewSubject => ({
    fileName: file.name,
    mimeType: file.mimeType,
    sizeBytes: file.sizeBytes,
    modifiedAt: file.createdAt,
    src: file.downloadUrl,
    downloadHref: file.downloadUrl,
});

/** The kind of preview a public file supports. */
export const publicFilePreviewKind = (file: PublicFile): MediaPreviewKind | null =>
    mediaPreviewKind({ fileName: file.name, mimeType: file.mimeType });

/**
 * Moves `current` by `delta` through `total` entries, wrapping at both ends.
 *
 * Wrapping rather than stopping at the edges: the arrows are the only way to move through
 * the set from inside the dialog, and a disabled arrow at the last item reads as "there is
 * nothing more" when there is — it is just behind you.
 */
export const stepIndex = (current: number, delta: number, total: number): number => {
    if (total <= 0) return 0;
    return (((current + delta) % total) + total) % total;
};

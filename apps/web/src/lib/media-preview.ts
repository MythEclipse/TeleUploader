import type { ObjectSummary } from './types';

export type MediaPreviewKind = 'image' | 'video' | 'audio';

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

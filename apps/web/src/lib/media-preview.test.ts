import { describe, expect, test } from 'bun:test';
import { mediaPreviewKind } from './media-preview';

const file = (fileName: string, mimeType: string, fileType = 'document') => ({
  fileName,
  mimeType,
  fileType,
});

describe('mediaPreviewKind', () => {
  test('recognizes image, audio and video MIME types', () => {
    expect(mediaPreviewKind(file('photo.webp', 'image/webp'))).toBe('image');
    expect(mediaPreviewKind(file('voice.ogg', 'audio/ogg'))).toBe('audio');
    expect(mediaPreviewKind(file('clip.mp4', 'video/mp4'))).toBe('video');
  });

  test('uses file extensions when the server reports an opaque MIME type', () => {
    expect(mediaPreviewKind(file('photo.png', 'application/octet-stream'))).toBe('image');
    expect(mediaPreviewKind(file('recording.m4a', 'application/octet-stream'))).toBe('audio');
    expect(mediaPreviewKind(file('movie.webm', 'application/octet-stream'))).toBe('video');
  });

  test('treats Telegram animations as video and leaves other documents alone', () => {
    expect(mediaPreviewKind(file('loop.gif', 'image/gif', 'animation'))).toBe('video');
    expect(mediaPreviewKind(file('clip', 'application/octet-stream', 'video'))).toBe('video');
    expect(mediaPreviewKind(file('voice', 'application/octet-stream', 'voice'))).toBe('audio');
    expect(mediaPreviewKind(file('photo', 'application/octet-stream', 'photo'))).toBe('image');
    expect(mediaPreviewKind(file('guide.pdf', 'application/pdf'))).toBeNull();
  });
});

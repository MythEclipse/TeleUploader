import { describe, expect, test } from 'bun:test';
import {
  mediaPreviewKind,
  previewSubjectOfObject,
  previewSubjectOfPublicFile,
  publicFilePreviewKind,
  stepIndex,
} from './media-preview';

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

describe('publicFilePreviewKind', () => {
  test('reads the public listing shape, not just the bucket shape', () => {
    const publicFile = {
      public_id: 'abc',
      file_name: 'clip.mp4',
      mime_type: 'video/mp4',
      size_bytes: 10,
      file_type: 'document',
      created_at: '2026-01-01T00:00:00.000Z',
      download_url: 'https://example.test/f/abc.mp4',
    };
    expect(publicFilePreviewKind(publicFile)).toBe('video');
    expect(
      publicFilePreviewKind({ ...publicFile, file_name: 'a.pdf', mime_type: 'application/pdf' }),
    ).toBeNull();
  });
});

describe('preview subjects', () => {
  test('maps a bucket object, keeping the bucket download URL as the link', () => {
    const subject = previewSubjectOfObject(
      {
        key: 'images/a.png',
        fileName: 'a.png',
        mimeType: 'image/png',
        sizeBytes: 42,
        fileType: 'document',
        etag: null,
        lastModified: '2026-01-02T00:00:00.000Z',
        downloadUrl: 'https://example.test/f/token.png',
      },
      'https://example.test/api/v1/buckets/b/download/images/a.png?org=o',
    );

    expect(subject.fileName).toBe('a.png');
    expect(subject.src).toBe('https://example.test/f/token.png');
    expect(subject.downloadHref).toContain('/api/v1/buckets/');
    expect(subject.modifiedAt).toBe('2026-01-02T00:00:00.000Z');
  });

  test('maps a public file, using its upload time as the timestamp', () => {
    const subject = previewSubjectOfPublicFile({
      public_id: 'abc',
      file_name: 'clip.mp4',
      mime_type: 'video/mp4',
      size_bytes: 2048,
      file_type: 'document',
      created_at: '2026-02-03T04:05:06.000Z',
      download_url: 'https://example.test/f/abc.mp4',
    });

    expect(subject.fileName).toBe('clip.mp4');
    expect(subject.src).toBe('https://example.test/f/abc.mp4');
    expect(subject.downloadHref).toBe('https://example.test/f/abc.mp4');
    expect(subject.modifiedAt).toBe('2026-02-03T04:05:06.000Z');
  });
});

describe('stepIndex', () => {
  test('wraps at both ends so the arrows never dead-end', () => {
    expect(stepIndex(0, 1, 3)).toBe(1);
    expect(stepIndex(2, 1, 3)).toBe(0);
    expect(stepIndex(0, -1, 3)).toBe(2);
  });

  test('returns 0 for an empty set instead of NaN', () => {
    expect(stepIndex(4, 1, 0)).toBe(0);
  });
});

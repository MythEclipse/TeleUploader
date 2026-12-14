import { describe, expect, test } from 'bun:test';
import {
    mediaPreviewKind,
    previewSubjectOfObject,
    previewSubjectOfPublicFile,
    publicFilePreviewKind,
    stepIndex,
} from './media-preview';
import type { ObjectSummary, PublicFile } from './types';

const kind = (fileName: string, mimeType: string | null) =>
    mediaPreviewKind({ fileName, mimeType });

describe('mediaPreviewKind', () => {
    test('recognizes image, audio and video MIME types', () => {
        expect(kind('photo.webp', 'image/webp')).toBe('image');
        expect(kind('voice.ogg', 'audio/ogg')).toBe('audio');
        expect(kind('clip.mp4', 'video/mp4')).toBe('video');
    });

    test('uses the extension when the stored MIME type is opaque', () => {
        expect(kind('photo.png', 'application/octet-stream')).toBe('image');
        expect(kind('recording.m4a', 'application/octet-stream')).toBe('audio');
        expect(kind('movie.webm', 'application/octet-stream')).toBe('video');
    });

    test('treats a missing MIME type as no opinion and falls back to the extension', () => {
        expect(kind('clip.mp4', null)).toBe('video');
        expect(kind('notes', null)).toBeNull();
    });

    test('leaves a document that no media element can show alone', () => {
        expect(kind('guide.pdf', 'application/pdf')).toBeNull();
        expect(kind('archive.zip', 'application/zip')).toBeNull();
    });
});

describe('publicFilePreviewKind', () => {
    test('reads the public listing shape', () => {
        const publicFile: PublicFile = {
            publicId: 'abc',
            name: 'clip.mp4',
            mimeType: 'video/mp4',
            sizeBytes: 10,
            createdAt: '2026-01-01T00:00:00.000Z',
            downloadUrl: 'https://example.test/f/abc.mp4',
        };

        expect(publicFilePreviewKind(publicFile)).toBe('video');
        expect(
            publicFilePreviewKind({ ...publicFile, name: 'a.pdf', mimeType: 'application/pdf' }),
        ).toBeNull();
    });
});

describe('preview subjects', () => {
    test('maps a bucket object, using the caller-supplied download URL as both src and link', () => {
        const object: ObjectSummary = {
            key: 'images/a.png',
            publicId: 'V1StGXR8_Z5jdHi6B-myT',
            name: 'a.png',
            mimeType: 'image/png',
            sizeBytes: 42,
            humanSize: '42 B',
            etag: null,
            createdAt: '2026-01-02T00:00:00.000Z',
        };

        const subject = previewSubjectOfObject(object, 'https://example.test/f/token.png');

        expect(subject.fileName).toBe('a.png');
        expect(subject.mimeType).toBe('image/png');
        expect(subject.sizeBytes).toBe(42);
        expect(subject.modifiedAt).toBe('2026-01-02T00:00:00.000Z');
        expect(subject.src).toBe('https://example.test/f/token.png');
        expect(subject.downloadHref).toBe('https://example.test/f/token.png');
    });

    test('falls back to the key basename when the object carries no name', () => {
        const object: ObjectSummary = {
            key: 'deep/path/clip.mp4',
            publicId: 'V1StGXR8_Z5jdHi6B-myT',
            name: null,
            mimeType: null,
            sizeBytes: 7,
            humanSize: '7 B',
            etag: null,
            createdAt: null,
        };

        expect(previewSubjectOfObject(object, '/f/x').fileName).toBe('clip.mp4');
    });

    test('maps a public file, whose download URL is its own', () => {
        const subject = previewSubjectOfPublicFile({
            publicId: 'abc',
            name: 'song.mp3',
            mimeType: 'audio/mpeg',
            sizeBytes: 1024,
            createdAt: '2026-02-03T04:05:06.000Z',
            downloadUrl: 'https://example.test/f/abc.mp3',
        });

        expect(subject.fileName).toBe('song.mp3');
        expect(subject.src).toBe('https://example.test/f/abc.mp3');
        expect(subject.downloadHref).toBe('https://example.test/f/abc.mp3');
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

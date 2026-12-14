import { describe, expect, test } from 'bun:test';
import { filterFileListing } from './file-listing';
import type { ObjectSummary } from './types';

const object = (key: string, sizeBytes: number, lastModified: string): ObjectSummary => ({
  key,
  fileName: key.split('/').at(-1) ?? key,
  mimeType: 'application/octet-stream',
  sizeBytes,
  fileType: 'file',
  etag: null,
  lastModified,
  downloadUrl: `https://example.test/${key}`,
});

const objects = [
  object('photos/cat-10.jpg', 120, '2026-04-02T00:00:00.000Z'),
  object('photos/cat-2.jpg', 240, '2026-04-03T00:00:00.000Z'),
  object('photos/dog.jpg', 240, '2026-04-01T00:00:00.000Z'),
];

describe('filterFileListing', () => {
  test('searches the current folder by name without matching sibling folders', () => {
    const result = filterFileListing({
      objects,
      prefixes: ['photos/2026/', 'photos/cats/'],
      prefix: 'photos/',
      search: 'CAT',
      sort: 'name',
    });

    expect(result.objects.map((item) => item.key)).toEqual([
      'photos/cat-2.jpg',
      'photos/cat-10.jpg',
    ]);
    expect(result.prefixes).toEqual(['photos/cats/']);
  });

  test('uses natural name order, newest date order, and largest-first size order', () => {
    const base = { objects, prefixes: [], prefix: 'photos/', search: '' };

    expect(
      filterFileListing({ ...base, sort: 'name' }).objects.map((item) => item.fileName),
    ).toEqual(['cat-2.jpg', 'cat-10.jpg', 'dog.jpg']);
    expect(
      filterFileListing({ ...base, sort: 'modified' }).objects.map((item) => item.fileName),
    ).toEqual(['cat-2.jpg', 'cat-10.jpg', 'dog.jpg']);
    expect(
      filterFileListing({ ...base, sort: 'size' }).objects.map((item) => item.fileName),
    ).toEqual(['cat-2.jpg', 'dog.jpg', 'cat-10.jpg']);
  });
});

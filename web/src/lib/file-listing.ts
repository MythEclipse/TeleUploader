import { displayKey, displayPrefix } from './format';
import type { ObjectSummary } from './types';

export type FileSort = 'name' | 'modified' | 'size';

export function filterFileListing({
  objects,
  prefixes,
  prefix,
  search,
  sort,
}: {
  objects: readonly ObjectSummary[];
  prefixes: readonly string[];
  prefix: string;
  search: string;
  sort: FileSort;
}): { objects: ObjectSummary[]; prefixes: string[] } {
  const query = search.trim().toLocaleLowerCase();
  const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });
  const matches = (name: string): boolean => !query || name.toLocaleLowerCase().includes(query);

  const visiblePrefixes = prefixes
    .filter((folder) => matches(displayPrefix(folder, prefix)))
    .sort((a, b) => collator.compare(displayPrefix(a, prefix), displayPrefix(b, prefix)));

  const visibleObjects = objects
    .filter((object) => matches(displayKey(object.key, prefix)))
    .sort((a, b) => {
      if (sort === 'modified') {
        const byDate = Date.parse(b.lastModified) - Date.parse(a.lastModified);
        if (Number.isFinite(byDate) && byDate !== 0) return byDate;
      }
      if (sort === 'size') {
        const bySize = b.sizeBytes - a.sizeBytes;
        if (bySize !== 0) return bySize;
      }
      return collator.compare(displayKey(a.key, prefix), displayKey(b.key, prefix));
    });

  return { objects: visibleObjects, prefixes: visiblePrefixes };
}

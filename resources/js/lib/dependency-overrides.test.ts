/**
 * Regression coverage for the `minimatch` security override.
 *
 * GHSA-p9q2-3w37-w9wr (CVE-2026-162207) affects minimatch >= 11.0.0, < 11.0.25.
 * Nodemon pulls minimatch in transitively, so `overrides.minimatch` is the
 * single control keeping the dev dependency patched. Main already moved that
 * override to 11.0.31; a later PR titled "bump minimatch to 11.0.25" would
 * have downgraded it. These tests pin the patched floor and require the
 * lockfile to resolve every minimatch copy to that same patched version, so
 * neither a downgrade nor lockfile drift (which breaks `npm ci`) lands again.
 */

import { describe, expect, test } from 'bun:test';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

// 11.0.25 is the first patch for GHSA-p9q2-3w37-w9wr; 11.0.31 is the version
// already adopted on main, so anything below it is a downgrade of that fix.
const GHSA_PATCHED_VERSION = '11.0.25';
const MINIMATCH_FLOOR = '11.0.31';

const root = new URL('../../../', import.meta.url);
const readJson = (relativePath: string): any =>
    JSON.parse(readFileSync(fileURLToPath(new URL(relativePath, root)), 'utf8'));

const atLeast = (version: string, minimum: string): boolean => {
    const actual = version.split('.').map(Number);
    const floor = minimum.split('.').map(Number);
    for (let i = 0; i < floor.length; i++) {
        const part = actual[i] ?? 0;
        if (part !== floor[i]) return part > floor[i];
    }
    return true;
};

const lockedMinimatchCopies = (): Array<[string, { version?: string; resolved?: string }]> => {
    const lock = readJson('package-lock.json');
    return Object.entries(lock.packages as Record<string, { version?: string; resolved?: string }>)
        .filter(([path]) => path === 'node_modules/minimatch' || path.endsWith('/minimatch'));
};

describe('minimatch security override', () => {
    test('package.json pins a version at or above the patched floor', () => {
        const pkg = readJson('package.json');
        const override = pkg.overrides?.minimatch;
        expect(typeof override).toBe('string');
        expect(atLeast(override, GHSA_PATCHED_VERSION)).toBe(true);
        expect(atLeast(override, MINIMATCH_FLOOR)).toBe(true);
    });

    test('the lockfile resolves every minimatch copy to the pinned override', () => {
        const pkg = readJson('package.json');
        const lock = readJson('package-lock.json');
        const copies = lockedMinimatchCopies();
        expect(copies.length).toBeGreaterThan(0);
        for (const [, entry] of copies) {
            expect(entry.version).toBe(pkg.overrides.minimatch);
            expect(entry.resolved).toContain(`/minimatch-${pkg.overrides.minimatch}.tgz`);
        }
    });

    test('no vulnerable minimatch version is locked', () => {
        for (const [path, entry] of lockedMinimatchCopies()) {
            expect(atLeast(entry.version!, GHSA_PATCHED_VERSION)).toBe(true);
            expect(atLeast(entry.version!, MINIMATCH_FLOOR)).toBe(true);
            expect(path).toBeTruthy();
        }
    });
});

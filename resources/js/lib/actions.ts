/**
 * The dashboard's write operations, as Inertia visits.
 *
 * ## Why there is no API client any more
 *
 * The previous dashboard spoke to `/api/v1` over `fetch`, so every mutation was a request
 * plus a cache invalidation plus a refetch. Inertia removes all three: a mutation is a
 * visit to a route, the server re-renders the page with fresh props, and Inertia swaps the
 * page in place. There is no client cache to invalidate because there is no client cache.
 *
 * ## Uploads and downloads stay outside Inertia
 *
 * Both are binary transfers. An upload needs `XMLHttpRequest` for its progress event
 * (`fetch` exposes no upload progress), and a download is a navigation the browser should
 * save. Those live in `./transfer.ts`, and they talk to the S3 surface and the upload route
 * directly — neither goes through a page render.
 */

import { router } from '@inertiajs/react';

import type { Organization } from './types';

/** The tenant a request is scoped to, as a query parameter the server resolves. */
const scoped = (path: string, orgSlug?: string): string =>
    orgSlug ? `${path}${path.includes('?') ? '&' : '?'}org=${encodeURIComponent(orgSlug)}` : path;

/**
 * Creates a bucket and re-renders the page that asked.
 *
 * `preserveScroll` keeps the visitor where they were: creating a bucket from a long list
 * should not scroll them back to the top, and Inertia's default would.
 */
export const createBucket = (params: { orgSlug: string; name: string }): void => {
    router.post(
        scoped(`/app/${params.orgSlug}/buckets`, params.orgSlug),
        { name: params.name },
        { preserveScroll: true },
    );
};

/** Deletes a bucket. The server refuses a non-empty one with a validation error. */
export const deleteBucket = (params: { orgSlug: string; name: string }): void => {
    router.delete(scoped(`/app/${params.orgSlug}/buckets/${encodeURIComponent(params.name)}`, params.orgSlug), {
        preserveScroll: true,
    });
};

/** Deletes one object, or every object under a folder prefix. */
export const deleteObject = (params: { orgSlug: string; bucket: string; key: string }): void => {
    const key = params.key
        .split('/')
        .map(encodeURIComponent)
        .join('/');

    router.delete(
        scoped(`/app/${params.orgSlug}/buckets/${encodeURIComponent(params.bucket)}/objects/${key}`, params.orgSlug),
        { preserveScroll: true },
    );
};

/** Renames an object, or every object under a folder prefix. */
export const moveObject = (params: {
    orgSlug: string;
    bucket: string;
    fromKey: string;
    toKey: string;
}): void => {
    router.post(
        scoped(`/app/${params.orgSlug}/buckets/${encodeURIComponent(params.bucket)}/move`, params.orgSlug),
        { from: params.fromKey, to: params.toKey },
        { preserveScroll: true },
    );
};

/** Issues an S3 key pair. The response carries the secret exactly once. */
export const createCredential = (params: { orgSlug: string }): void => {
    router.post(scoped(`/app/${params.orgSlug}/credentials`, params.orgSlug), {}, { preserveScroll: true });
};

/** Revokes an S3 key pair. */
export const deleteCredential = (params: { orgSlug: string; id: string }): void => {
    router.delete(
        scoped(`/app/${params.orgSlug}/credentials/${encodeURIComponent(params.id)}`, params.orgSlug),
        { preserveScroll: true },
    );
};

/** Switches the active workspace by navigating to its dashboard. */
export const switchOrganization = (organization: Organization): void => {
    router.visit(`/app/${organization.slug}/dashboard`);
};

/** Signs out: a form post, so the session cookie is cleared server-side. */
export const logout = (): void => {
    router.post('/logout');
};

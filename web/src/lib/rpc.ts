/**
 * The active tenant scope.
 *
 * ## How the organization reaches the server
 *
 * Every `/api/v1` endpoint is tenant-scoped, and none of them takes an organization
 * argument: the server resolves it from `?org=<slug>` and refuses a slug the caller is not
 * a member of. That is deliberate — an endpoint cannot forget to scope itself — and it
 * means the CLIENT has to put the slug on the URL. `./api.ts` reads it from the store below
 * at call time.
 *
 * ## Why a store rather than threading the slug through every call
 *
 * Threading it would mean every `queryOptions` and every `mutate` takes a slug the client
 * ignores — noise at twenty call sites, and one omission away from a request landing in the
 * caller's DEFAULT organization instead of the one on screen. A module-level store is set
 * once by the route guard that resolved the tenant, and every subsequent call is scoped
 * without knowing it.
 *
 * The failure mode is worth naming: a stale store would read another tenant's data. That is
 * prevented by setting it in `beforeLoad` BEFORE any prefetch, and by the server refusing a
 * non-member slug rather than falling back to the caller's own.
 */

import { Store } from '@tanstack/store';

/**
 * The organization slug every request is scoped to.
 *
 * Empty until a route resolves a tenant. A request made in that window is answered for the
 * caller's own organization — which is why the guards set this before they prefetch, and
 * why every `queryOptions` in `./queries.ts` is `enabled` only when a slug is present.
 */
export const tenantStore = new Store<string>('');

/**
 * Publishes the tenant for every subsequent request.
 *
 * @param slug - The organization slug the route resolved.
 */
export const setTenant = (slug: string): void => {
  tenantStore.setState(() => slug);
};

/** The current tenant slug. Empty before a route resolves one. */
export const currentTenant = (): string => tenantStore.state;

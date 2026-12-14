/**
 * The dashboard's data layer, over the `/api/v1` JSON API.
 *
 * ## Why this is a plain fetch wrapper
 *
 * The previous client spoke oRPC at `/rpc`, which required the server to build and expose
 * an oRPC router. The backend is Rust now, and it serves a documented JSON API under
 * `/api/v1` instead — the same routes, the same tenant scoping, no RPC envelope. Keeping
 * oRPC would have meant porting a second transport for one client.
 *
 * What is preserved is the shape the rest of the app depends on: every method returns the
 * interface from `./types`, so a call site writes `api.listBuckets()` and gets
 * `ListBucketsResponse`, and a change to a response body fails to compile at the call
 * sites that relied on the old one.
 *
 * ## Tenant scoping
 *
 * Every request carries `?org=<slug>`, read at CALL time rather than at module load — the
 * slug is unknown until a route resolves it. A request made before any route resolves one
 * is answered for the caller's own organization, which is why the guards set the tenant
 * before they prefetch and why every query is `enabled` only when a slug is present.
 *
 * ## Upload and download are absent, deliberately
 *
 * Both are binary transfers and live in `./client.ts`, where the body is a stream rather
 * than JSON.
 */

import { currentTenant } from './rpc';
import type {
  BucketUsageResponse,
  CreateBucketResponse,
  CreateCredentialResponse,
  CredentialSummary,
  ListBucketsResponse,
  ListCredentialsResponse,
  ListObjectsResponse,
  ListOrganizationsResponse,
  MoveObjectResponse,
  ObjectSearchHit,
  SearchObjectsResponse,
  StorageEndpointResponse,
  StorageUsageResponse,
  SuccessResponse,
} from './types';

/**
 * The API origin.
 *
 * Empty, so every request is same-origin: the SPA is served by the same process that
 * answers `/api/v1`, and a configurable origin would let a misconfiguration point the
 * dashboard at another deployment's API.
 */
const API_BASE = '';

/** Builds a URL with the tenant attached. */
const url = (path: string, params?: Record<string, string | undefined>): string => {
  const search = new URLSearchParams();

  const tenant = currentTenant();
  if (tenant) search.set('org', tenant);

  for (const [key, value] of Object.entries(params ?? {})) {
    if (value !== undefined && value !== '') search.set(key, value);
  }

  const query = search.toString();
  return `${API_BASE}/api/v1${path}${query ? `?${query}` : ''}`;
};

/**
 * A failed request, carrying the status and the server's own message.
 *
 * The message matters: the API distinguishes a 403 ("you are not a member of that
 * organization") from a 401 ("sign in") from a 409 ("the bucket is not empty"), and a
 * generic "request failed" would throw that away at the exact moment a user needs it.
 */
export class ApiError extends Error {
  constructor(
    readonly status: number,
    message: string,
  ) {
    super(message);
    this.name = 'ApiError';
  }
}

/** Parses a response, raising {@link ApiError} for a non-2xx status. */
async function parse<T>(response: Response): Promise<T> {
  if (response.status === 204) {
    return { success: true } as T;
  }

  const text = await response.text();

  if (!response.ok) {
    let message = text;
    try {
      const body = JSON.parse(text) as { error?: string };
      if (body.error) message = body.error;
    } catch {
      // A non-JSON error body is still worth surfacing verbatim.
    }
    throw new ApiError(response.status, message || `Request failed (${response.status})`);
  }

  if (!text) return { success: true } as T;
  return JSON.parse(text) as T;
}

/** Issues a request and parses the body. */
async function request<T>(
  path: string,
  init?: RequestInit & { params?: Record<string, string | undefined> },
): Promise<T> {
  const { params, ...rest } = init ?? {};

  const response = await fetch(url(path, params), {
    credentials: 'same-origin',
    ...rest,
    headers: {
      ...(rest.body ? { 'content-type': 'application/json' } : {}),
      ...rest.headers,
    },
  });

  return parse<T>(response);
}

/** The dashboard's data operations, each with its response shape attached. */
export const api = {
  /** The caller's organization memberships. */
  listOrganizations: (): Promise<ListOrganizationsResponse> =>
    request<ListOrganizationsResponse>('/organizations'),

  /** Every bucket in the active tenant. */
  listBuckets: (): Promise<ListBucketsResponse> => request<ListBucketsResponse>('/buckets'),

  /** Creates a bucket. The server validates the name against the S3 rules. */
  createBucket: (name: string): Promise<CreateBucketResponse> =>
    request<CreateBucketResponse>('/buckets', {
      method: 'POST',
      body: JSON.stringify({ name }),
    }),

  /**
   * Deletes a bucket.
   *
   * The server refuses a non-empty bucket with 409 before deleting, so this response is
   * honest — unlike {@link api.deleteObject}.
   */
  deleteBucket: (bucket: string): Promise<SuccessResponse> =>
    request<SuccessResponse>(`/buckets/${encodeURIComponent(bucket)}`, { method: 'DELETE' }),

  /**
   * One level of a bucket's listing.
   *
   * `delimiter: '/'` is the default because the server groups a key containing the
   * delimiter into a folder entry, so drilling down means changing `prefix` rather than
   * asking for a flat list.
   */
  listObjects: (params: {
    bucket: string;
    prefix?: string;
    delimiter?: string;
    maxKeys?: number;
  }): Promise<ListObjectsResponse> =>
    request<ListObjectsResponse>(`/buckets/${encodeURIComponent(params.bucket)}/objects`, {
      params: {
        prefix: params.prefix,
        delimiter: params.delimiter ?? '/',
        'max-keys': params.maxKeys?.toString(),
      },
    }),

  /**
   * Soft-deletes one object.
   *
   * ## This response cannot be trusted for existence
   *
   * A delete of a key that never existed succeeds, because S3 is idempotent here and a
   * client retrying a delete after a timeout must not see an error. A caller that needs to
   * know whether the key was really there must re-list the prefix — see
   * `file-browser.tsx`, which does exactly that.
   */
  deleteObject: (params: { bucket: string; key: string }): Promise<SuccessResponse> =>
    request<SuccessResponse>(
      `/buckets/${encodeURIComponent(params.bucket)}/${params.key
        .split('/')
        .map(encodeURIComponent)
        .join('/')}`,
      { method: 'DELETE' },
    ),

  /** Renames an object or every object under a folder prefix. */
  moveObject: (params: {
    bucket: string;
    fromKey: string;
    toKey: string;
  }): Promise<MoveObjectResponse> =>
    request<MoveObjectResponse>(`/buckets/${encodeURIComponent(params.bucket)}/move`, {
      method: 'POST',
      body: JSON.stringify({ from: params.fromKey, to: params.toKey }),
    }),

  /** One bucket's object count and byte total. */
  bucketUsage: (bucket: string): Promise<BucketUsageResponse> =>
    request<BucketUsageResponse>(`/buckets/${encodeURIComponent(bucket)}/usage`),

  /** Organization-wide totals, per bucket. */
  storageUsage: (): Promise<StorageUsageResponse> => request<StorageUsageResponse>('/storage'),

  /** The S3 endpoint a user pastes into a client. */
  storageEndpoint: (): Promise<StorageEndpointResponse> =>
    request<StorageEndpointResponse>('/storage/endpoint'),

  /** Search across the tenant's object keys. */
  search: (term: string): Promise<SearchObjectsResponse> =>
    request<SearchObjectsResponse>('/search', { params: { q: term } }),

  /** The tenant's S3 key pairs. Summaries only — never a secret. */
  listCredentials: (): Promise<ListCredentialsResponse> =>
    request<ListCredentialsResponse>('/credentials'),

  /**
   * Issues an S3 key pair.
   *
   * The response carries `secretKey` EXACTLY ONCE. No later read can reproduce it, because
   * the listing path never selects that column.
   */
  createCredential: (label?: string): Promise<CreateCredentialResponse> =>
    request<CreateCredentialResponse>('/credentials', {
      method: 'POST',
      body: JSON.stringify({ label }),
    }),

  /** Revokes one key pair. */
  deleteCredential: (id: string): Promise<SuccessResponse> =>
    request<SuccessResponse>(`/credentials/${encodeURIComponent(id)}`, { method: 'DELETE' }),
};

/** Re-exported so a caller needs one import for the data surface and its types. */
export type {
  BucketUsageResponse,
  CreateBucketResponse,
  CreateCredentialResponse,
  CredentialSummary,
  ListBucketsResponse,
  ListCredentialsResponse,
  ListObjectsResponse,
  ListOrganizationsResponse,
  MoveObjectResponse,
  ObjectSearchHit,
  SearchObjectsResponse,
  StorageEndpointResponse,
  StorageUsageResponse,
  SuccessResponse,
};

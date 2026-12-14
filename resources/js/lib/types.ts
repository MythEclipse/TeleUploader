/**
 * The shapes the server sends as Inertia props.
 *
 * ## Why these types exist at all
 *
 * Inertia props are untyped JSON at the wire level. Declaring them once here means a page
 * writes `Dashboard({ usage }: DashboardProps)` and gets a compile error when the server
 * starts sending a different shape, instead of a runtime `undefined` deep inside a render.
 *
 * Every type mirrors a `json!({ … })` in `src/services/usage.rs` and a `props! { … }` in
 * `src/http/handlers/pages.rs`. The field names are the server's, verbatim — a client-side
 * rename would be a second vocabulary to keep in sync, and it is always the one that drifts.
 */

/** An organization the caller belongs to. */
export interface Organization {
    readonly id: string;
    readonly name: string;
    readonly slug: string;
    readonly role?: string;
}

/** The `auth` shared prop. */
export interface AuthProps {
    readonly signedIn: boolean;
    readonly userId?: string | null;
    readonly email?: string | null;
    readonly name?: string | null;
    readonly canWrite: boolean;
    readonly googleEnabled: boolean;
    readonly organizations: readonly Organization[];
}

/** The props every page receives, from `HandleInertiaRequests`. */
export interface SharedProps {
    readonly appName: string;
    readonly auth: AuthProps;
    readonly csrfToken: string;
    readonly flash?: { readonly type?: string; readonly message?: string } | null;
    readonly [key: string]: unknown;
}

/** One bucket, with its live object count — `list_buckets`. */
export interface BucketSummary {
    readonly name: string;
    readonly objects: number;
    readonly createdAt?: string | null;
}

/** One object in a bucket listing — `list_objects`. */
export interface ObjectSummary {
    readonly key: string;
    readonly name: string | null;
    readonly sizeBytes: number;
    readonly humanSize: string;
    readonly mimeType: string | null;
    readonly etag: string | null;
    readonly createdAt: string | null;
}

/** One bucket's storage totals — `storage_usage`. */
export interface BucketUsage {
    readonly bucket: string;
    readonly objects: number;
    readonly bytes: number;
    readonly humanBytes: string;
}

/** Organization-wide storage totals — `storage_usage`. */
export interface StorageUsage {
    readonly totalBytes: number;
    readonly humanTotalBytes: string;
    readonly totalObjects: number;
    readonly bucketCount: number;
    readonly buckets: readonly BucketUsage[];
}

/** The S3 connection settings a user pastes into a client. */
export interface StorageEndpoint {
    readonly endpoint: string;
    readonly region: string;
    readonly pathStyle: boolean;
}

/** One S3 key pair — `list_credentials`. Never carries the secret. */
export interface CredentialSummary {
    readonly id: string;
    readonly accessKey: string;
    readonly label: string | null;
    readonly createdAt: string | null;
    readonly lastUsedAt: string | null;
}

/** The object listing the bucket page receives — `list_objects`. */
export interface ObjectListing {
    readonly bucket: string;
    readonly prefix: string;
    readonly folders: readonly string[];
    readonly files: readonly ObjectSummary[];
}

/** A publicly shared file, as the home page lists it. */
export interface PublicFile {
    readonly publicId: string;
    readonly name: string;
    readonly sizeBytes: number;
    readonly mimeType: string | null;
    readonly createdAt: string | null;
    readonly downloadUrl: string;
}

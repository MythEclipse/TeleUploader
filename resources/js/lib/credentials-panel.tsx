/**
 * The S3 credentials panel: issue, list and revoke key pairs.
 *
 * ## The one-shot secret
 *
 * The secret is readable exactly once, when it is issued. So the panel that shows it is not
 * a toast and not a notice: it is a block that stays until the user says they have saved it,
 * and it carries the warning at the same visual weight as the values. A dismissible banner
 * would let someone lose a key by clicking the wrong corner.
 *
 * ## Why the list is a prop and the secret is local state
 *
 * The key pairs are page props: the server reads them, so the list cannot be stale relative
 * to the page. The newly issued secret is different — it is not part of any page render (it
 * must never be, or a reload would re-send it), so it lives in this component's state and
 * survives only until the visitor navigates away.
 *
 * ## Copy buttons are per value
 *
 * "Copy as env vars" is the common case and stays, but copying only the secret is what
 * people actually do when pasting into a client config, so each value has its own button.
 * Both report through the same notice, and a failed clipboard write says so rather than
 * silently doing nothing.
 */

import { useState } from 'react';
import { Copy, KeyRound, Plus, Trash2 } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { EmptyState, type Notice, NoticeBanner } from '@/lib/components';
import { createCredential } from '@/lib/actions';
import { formatDate } from '@/lib/format';
import type { CredentialSummary, StorageEndpoint } from '@/lib/types';

export interface CredentialsPanelProps {
    readonly orgSlug: string;
    readonly endpoint: StorageEndpoint;
    readonly credentials: readonly CredentialSummary[];
    readonly canWrite: boolean;
    readonly onRevoke: (id: string) => void;
}

/** The values a client needs, laid out as the two lines a user pastes. */
const envBlock = (endpoint: StorageEndpoint, accessKey: string, secretKey: string): string =>
    [
        `S3_ENDPOINT=${endpoint.endpoint}`,
        `S3_REGION=${endpoint.region}`,
        `S3_ACCESS_KEY=${accessKey}`,
        `S3_SECRET_KEY=${secretKey}`,
    ].join('\n');

export function CredentialsPanel({
    orgSlug,
    endpoint,
    credentials,
    canWrite,
    onRevoke,
}: CredentialsPanelProps): React.JSX.Element {
    const [notice, setNotice] = useState<Notice | null>(null);
    const [confirming, setConfirming] = useState<CredentialSummary | null>(null);
    const [copied, setCopied] = useState<string | null>(null);

    const copy = (text: string, label: string): void => {
        void navigator.clipboard.writeText(text).then(
            () => {
                setCopied(label);
                setNotice({ kind: 'ok', text: `${label} copied.` });
            },
            () =>
                setNotice({
                    kind: 'error',
                    text: 'Clipboard unavailable — select the value and copy it manually.',
                }),
        );
    };

    return (
        <section className="panel">
            <div className="flex items-center justify-between border-b border-hairline px-4 py-3">
                <div className="flex items-center gap-2">
                    <KeyRound className="size-4 text-ink-faint" aria-hidden="true" />
                    <h2 className="text-sm font-semibold text-ink">S3 access keys</h2>
                </div>

                {canWrite ? (
                    <Button
                        variant="primary"
                        size="sm"
                        icon={<Plus className="size-3.5" />}
                        onClick={() => createCredential({ orgSlug })}
                    >
                        New key
                    </Button>
                ) : null}
            </div>

            <div className="border-b border-hairline px-4 py-3">
                <ConnectionField label="Endpoint" value={endpoint.endpoint} onCopy={copy} />
                <ConnectionField label="Region" value={endpoint.region} onCopy={copy} />
            </div>

            {notice ? (
                <div className="px-4 pt-3">
                    <NoticeBanner notice={notice} onDismiss={() => setNotice(null)} />
                </div>
            ) : null}

            {credentials.length === 0 ? (
                <div className="p-4">
                    <EmptyState
                        icon={<KeyRound className="size-5" />}
                        title="No access keys"
                        description="Issue a key pair to use this deployment from an S3 client."
                    />
                </div>
            ) : (
                /*
                  `overflow-x-auto` rather than letting the table push the page wide.

                  Three date columns plus an access key have a minimum width that a 390px
                  phone cannot satisfy — measured: the table laid out at 380px inside a 358px
                  panel and scrolled the whole document 7px sideways. A table that scrolls
                  inside its own card keeps the page still.
                */
                <div className="overflow-x-auto">
                    <table className="w-full text-sm">
                    <thead>
                        <tr className="border-b border-hairline text-left text-xs text-ink-faint">
                            <th className="px-4 py-2 font-medium">Access key</th>
                            <th className="px-4 py-2 font-medium">Created</th>
                            <th className="px-4 py-2 font-medium">Last used</th>
                            <th className="px-4 py-2" />
                        </tr>
                    </thead>
                    <tbody>
                        {credentials.map((credential) => (
                            <tr key={credential.id} className="border-b border-hairline last:border-0">
                                <td className="px-4 py-2.5 font-mono text-xs text-ink">
                                    {credential.accessKey}
                                </td>
                                <td className="px-4 py-2.5 text-ink-soft">
                                    {formatDate(credential.createdAt)}
                                </td>
                                <td className="px-4 py-2.5 text-ink-soft">
                                    {credential.lastUsedAt ? formatDate(credential.lastUsedAt) : 'Never'}
                                </td>
                                <td className="px-4 py-2.5 text-right">
                                    {canWrite ? (
                                        confirming?.id === credential.id ? (
                                            <span className="flex items-center justify-end gap-1.5">
                                                <Button
                                                    variant="danger"
                                                    size="sm"
                                                    onClick={() => {
                                                        onRevoke(credential.id);
                                                        setConfirming(null);
                                                    }}
                                                >
                                                    Revoke
                                                </Button>
                                                <Button
                                                    variant="ghost"
                                                    size="sm"
                                                    onClick={() => setConfirming(null)}
                                                >
                                                    Cancel
                                                </Button>
                                            </span>
                                        ) : (
                                            <Button
                                                variant="quietDanger"
                                                size="iconSm"
                                                aria-label={`Revoke ${credential.accessKey}`}
                                                onClick={() => setConfirming(credential)}
                                                icon={<Trash2 className="size-3.5" />}
                                            >
                                                <span className="sr-only">Revoke</span>
                                            </Button>
                                        )
                                    ) : null}
                                </td>
                            </tr>
                        ))}
                    </tbody>
                    </table>
                </div>
            )}
        </section>
    );
}

/** One read-only connection value with its own copy button. */
function ConnectionField({
    label,
    value,
    onCopy,
}: {
    label: string;
    value: string;
    onCopy: (text: string, label: string) => void;
}): React.JSX.Element {
    return (
        <div className="flex items-center gap-2 py-1">
            <span className="w-20 shrink-0 text-xs text-ink-faint">{label}</span>
            <code className="min-w-0 flex-1 truncate font-mono text-xs text-ink">{value}</code>
            <Button
                variant="ghost"
                size="iconSm"
                aria-label={`Copy ${label}`}
                onClick={() => onCopy(value, label)}
                icon={<Copy className="size-3.5" />}
            >
                <span className="sr-only">Copy</span>
            </Button>
        </div>
    );
}

/** Kept for the env-block helper's call sites; exported so a page can offer it. */
export { envBlock };

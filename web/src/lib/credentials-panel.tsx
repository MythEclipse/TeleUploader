/**
 * The S3 credentials panel: issue, list and revoke key pairs.
 *
 * ## The one-shot secret
 *
 * The secret is readable exactly once, when it is issued. So the panel that
 * shows it is not a toast and not a notice: it is a block that stays until the
 * user says they have saved it, and it carries the warning in the same visual
 * weight as the values. A dismissible banner would let someone lose a key by
 * clicking the wrong corner.
 *
 * ## Copy buttons are per value
 *
 * "Copy as env vars" is the common case and stays, but copying only the secret
 * is what people actually do when pasting into a client config, so each value
 * has its own button. Both report through the same notice, and a failed
 * clipboard write says so rather than silently doing nothing.
 */

import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { useSelector } from '@tanstack/react-store';
import { Store } from '@tanstack/store';
import { Check, Copy, KeyRound, Plus, ShieldAlert, Trash2 } from 'lucide-react';
import { Badge } from '../components/ui/badge';
import { Button } from '../components/ui/button';
import {
  Table,
  TableBody,
  TableCaption,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  TableWrap,
} from '../components/ui/table';
import { api } from './api';
import { ConfirmDialog, EmptyState, type Notice, NoticeBanner } from './components';
import { formatDate } from './format';
import { credentialsQuery } from './queries';
import { keys } from './query-keys';
import type { CreateCredentialResponse, CredentialSummary } from './types';

interface CredentialUiState {
  readonly issued: CreateCredentialResponse | null;
  readonly notice: Notice | null;
  readonly confirming: CredentialSummary | null;
  readonly pendingId: string | null;
}

const credentialStore = new Store<CredentialUiState>({
  issued: null,
  notice: null,
  confirming: null,
  pendingId: null,
});

const patchUi = (change: Partial<CredentialUiState>): void => {
  credentialStore.setState((state) => ({ ...state, ...change }));
};

export interface CredentialsPanelProps {
  readonly orgSlug: string;
  readonly canWrite: boolean;
}

export function CredentialsPanel({ orgSlug, canWrite }: CredentialsPanelProps): React.JSX.Element {
  const queryClient = useQueryClient();
  const issued = useSelector(credentialStore, (state) => state.issued);
  const notice = useSelector(credentialStore, (state) => state.notice);
  const confirming = useSelector(credentialStore, (state) => state.confirming);
  const pendingId = useSelector(credentialStore, (state) => state.pendingId);

  const list = useQuery(credentialsQuery({ orgSlug }));
  const credentials = list.data?.credentials ?? [];

  const copy = (text: string, label: string): void => {
    void navigator.clipboard.writeText(text).then(
      () => patchUi({ notice: { kind: 'ok', text: `${label} copied.` } }),
      () =>
        patchUi({
          notice: {
            kind: 'error',
            text: 'Clipboard unavailable — select the value and copy it manually.',
          },
        }),
    );
  };

  const createMutation = useMutation({
    mutationFn: async () => api.createCredential(),
    onSuccess: (created) => {
      patchUi({ issued: created, notice: null });
    },
    onError: (error) => {
      patchUi({ notice: { kind: 'error', text: `Could not issue a key: ${messageOf(error)}` } });
    },
    onSettled: () => {
      void queryClient.invalidateQueries({ queryKey: keys.credentials(orgSlug) });
    },
  });

  const revokeMutation = useMutation({
    mutationFn: async (credential: CredentialSummary) => {
      patchUi({ pendingId: credential.id });
      await api.deleteCredential(credential.id);
      return credential.accessKey;
    },
    onSuccess: (accessKey) => {
      patchUi({
        confirming: null,
        pendingId: null,
        notice: { kind: 'ok', text: `Revoked ${accessKey}. Clients using it now get 403.` },
      });
    },
    onError: (error) => {
      patchUi({
        confirming: null,
        pendingId: null,
        notice: { kind: 'error', text: `Could not revoke: ${messageOf(error)}` },
      });
    },
    onSettled: () => {
      void queryClient.invalidateQueries({ queryKey: keys.credentials(orgSlug) });
    },
  });

  return (
    <section aria-labelledby="credentials-heading" className="space-y-3">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <h2 id="credentials-heading" className="text-[0.9375rem] font-semibold text-ink">
            S3 credentials
          </h2>
          <p className="mt-0.5 max-w-2xl text-[0.8125rem] leading-relaxed text-ink-soft">
            Each workspace has its own key pairs. The secret is shown once when issued and cannot be
            read again — revoke and issue a new pair if it is lost.
          </p>
        </div>
        {canWrite ? (
          <Button
            variant="primary"
            size="sm"
            icon={<Plus />}
            disabled={createMutation.isPending}
            onClick={() => createMutation.mutate()}
          >
            {createMutation.isPending ? 'Issuing…' : 'Issue new key pair'}
          </Button>
        ) : null}
      </div>

      {notice ? <NoticeBanner notice={notice} onDismiss={() => patchUi({ notice: null })} /> : null}

      {issued ? (
        <div className="panel overflow-hidden" role="status">
          <div className="flex items-center gap-2 border-b border-hairline bg-warning-soft px-4 py-2.5">
            <ShieldAlert className="size-4 text-warning" aria-hidden="true" />
            <h3 className="text-[0.8125rem] font-semibold text-warning">
              Copy this secret now — it will not be shown again
            </h3>
          </div>

          <dl className="divide-y divide-hairline">
            <SecretRow
              label="Access key"
              value={issued.credential.accessKey}
              onCopy={() => copy(issued.credential.accessKey, 'Access key')}
            />
            <SecretRow
              label="Secret key"
              value={issued.secretKey}
              onCopy={() => copy(issued.secretKey, 'Secret key')}
            />
            <div className="flex flex-col gap-1 px-4 py-2.5 sm:flex-row sm:items-center sm:gap-4">
              <dt className="w-28 shrink-0 text-xs font-medium text-ink-soft">Label</dt>
              <dd className="min-w-0 flex-1 text-[0.8125rem] text-ink">
                {issued.credential.label ?? '—'}
              </dd>
            </div>
          </dl>

          <div className="flex flex-wrap items-center justify-end gap-2 border-t border-hairline bg-panel-inset px-4 py-3">
            <Button
              variant="secondary"
              size="sm"
              icon={<Copy />}
              onClick={() =>
                copy(
                  `AWS_ACCESS_KEY_ID=${issued.credential.accessKey}\nAWS_SECRET_ACCESS_KEY=${issued.secretKey}`,
                  'Environment variables',
                )
              }
            >
              Copy as env vars
            </Button>
            <Button
              variant="primary"
              size="sm"
              icon={<Check />}
              onClick={() => patchUi({ issued: null })}
            >
              I have saved it
            </Button>
          </div>
        </div>
      ) : null}

      {list.isError ? (
        <p className="callout callout--danger" role="alert">
          Could not list credentials: {messageOf(list.error)}
        </p>
      ) : null}

      {credentials.length === 0 && !list.isPending ? (
        <div className="panel">
          <EmptyState
            icon={<KeyRound className="size-5" />}
            title="No key pairs yet"
            description={
              canWrite
                ? 'Issue one to reach these buckets from aws-cli, rclone or the Docker registry client.'
                : 'Sign in to issue a key pair.'
            }
          />
        </div>
      ) : null}

      {credentials.length > 0 ? (
        <div className="panel overflow-hidden">
          <TableWrap>
            <Table>
              <TableCaption>S3 key pairs for this workspace</TableCaption>
              <TableHeader>
                <TableRow>
                  {/* The access key is the longest value, so it takes the slack. */}
                  <TableHead className="w-full">Access key</TableHead>
                  <TableHead className="w-px">Label</TableHead>
                  <TableHead className="hidden w-px sm:table-cell">Last used</TableHead>
                  <TableHead className="hidden w-px sm:table-cell">Created</TableHead>
                  <TableHead className="w-px text-right">
                    <span className="sr-only">Actions</span>
                  </TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {credentials.map((credential) => (
                  <TableRow key={credential.id} pending={pendingId === credential.id}>
                    <TableCell>
                      <code className="code-chip">{credential.accessKey}</code>
                    </TableCell>
                    <TableCell className="text-ink-soft">
                      {credential.label ? (
                        credential.label
                      ) : (
                        <Badge tone="outline">env-seeded</Badge>
                      )}
                    </TableCell>
                    <TableCell className="hidden whitespace-nowrap text-ink-soft sm:table-cell">
                      {credential.lastUsedAt ? (
                        formatDate(credential.lastUsedAt)
                      ) : (
                        <span className="text-ink-faint">never</span>
                      )}
                    </TableCell>
                    <TableCell className="hidden whitespace-nowrap text-ink-soft sm:table-cell">
                      {formatDate(credential.createdAt)}
                    </TableCell>
                    <TableCell>
                      <div className="flex justify-end">
                        {canWrite ? (
                          <Button
                            variant="quietDanger"
                            size="sm"
                            icon={<Trash2 />}
                            disabled={pendingId === credential.id}
                            onClick={() => patchUi({ confirming: credential })}
                          >
                            Revoke
                          </Button>
                        ) : null}
                      </div>
                    </TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          </TableWrap>
        </div>
      ) : null}

      {confirming ? (
        <ConfirmDialog
          title="Revoke key pair"
          description="Any client using this key gets 403 immediately."
          confirmLabel="Revoke"
          busy={pendingId === confirming.id}
          onCancel={() => patchUi({ confirming: null })}
          onConfirm={() => revokeMutation.mutate(confirming)}
        >
          <p className="text-ink">
            Revoke <code className="code-chip">{confirming.accessKey}</code>?
          </p>
          <p className="mt-2 text-[0.8125rem] text-ink-soft">
            This cannot be undone — issue a new pair to restore access.
          </p>
        </ConfirmDialog>
      ) : null}
    </section>
  );
}

function SecretRow({
  label,
  value,
  onCopy,
}: {
  label: string;
  value: string;
  onCopy: () => void;
}): React.JSX.Element {
  return (
    <div className="flex flex-col gap-1 px-4 py-2.5 sm:flex-row sm:items-center sm:gap-4">
      <dt className="w-28 shrink-0 text-xs font-medium text-ink-soft">{label}</dt>
      <dd className="flex min-w-0 flex-1 items-center gap-2">
        <code className="code-chip min-w-0 flex-1 truncate">{value}</code>
        <Button
          variant="ghost"
          size="iconSm"
          onClick={onCopy}
          aria-label={`Copy ${label.toLowerCase()}`}
          title="Copy"
          icon={<Copy />}
        />
      </dd>
    </div>
  );
}

const messageOf = (error: unknown): string =>
  error instanceof Error ? error.message : 'Request failed';

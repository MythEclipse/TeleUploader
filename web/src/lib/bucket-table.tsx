/**
 * The bucket list, with create and delete.
 *
 * ## Two dialogs, not one
 *
 * Creating a bucket is a form; deleting one is a question. They are different
 * shapes, so they use different ui-sdk primitives: `Dialog` for the form (it
 * may be dismissed while typing, and it has to stay open when the server
 * rejects a name), and `AlertDialog` for the delete (always modal, never
 * dismissed by a stray outside press, so a half-read warning cannot be thrown
 * away by accident).
 *
 * ## State
 *
 * One `Store` for the panel's own UI state — no `useState`, which this repo
 * forbids. The mutations stay exactly as they were: same invalidation keys,
 * same 409 handling. Only the presentation changed.
 */

import { useForm } from '@tanstack/react-form';
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { useSelector } from '@tanstack/react-store';
import { Store } from '@tanstack/store';
import {
  Dialog,
  DialogBackdrop,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogTitle,
} from '@ui-sdk/react/dialog';
import { Database, Plus } from 'lucide-react';
import { Badge } from '../components/ui/badge';
import { Button } from '../components/ui/button';
import { Input, TextField } from '../components/ui/input';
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
import { keys } from './query-keys';
import type { BucketSummary } from './types';

interface BucketUiState {
  readonly notice: Notice | null;
  readonly confirming: BucketSummary | null;
  readonly pending: string | null;
}

const bucketStore = new Store<BucketUiState>({ notice: null, confirming: null, pending: null });

const patchBucketUi = (change: Partial<BucketUiState>): void => {
  bucketStore.setState((state) => ({ ...state, ...change }));
};

/** Whether the create dialog is up. Separate from the panel state: it outlives a re-render of the list. */
const createOpenStore = new Store(false);

export interface BucketTableProps {
  readonly buckets: readonly BucketSummary[];
  readonly orgSlug: string;
  readonly canWrite: boolean;
  readonly onOpen: (name: string) => void;
}

export function BucketTable({
  buckets,
  orgSlug,
  canWrite,
  onOpen,
}: BucketTableProps): React.JSX.Element {
  const queryClient = useQueryClient();
  const notice = useSelector(bucketStore, (state) => state.notice);
  const confirming = useSelector(bucketStore, (state) => state.confirming);
  const pending = useSelector(bucketStore, (state) => state.pending);

  const invalidate = async (): Promise<void> => {
    await Promise.all([
      queryClient.invalidateQueries({ queryKey: keys.bucketList(orgSlug) }),
      queryClient.invalidateQueries({ queryKey: keys.storageUsage(orgSlug) }),
    ]);
  };

  const deleteMutation = useMutation({
    mutationFn: async (bucket: BucketSummary) => {
      patchBucketUi({ pending: bucket.name });
      await api.deleteBucket(bucket.name);
      return bucket.name;
    },
    onSuccess: (name) => {
      patchBucketUi({
        confirming: null,
        pending: null,
        notice: { kind: 'ok', text: `Deleted bucket "${name}".` },
      });
    },
    onError: (error, bucket) => {
      patchBucketUi({
        confirming: null,
        pending: null,
        notice: {
          kind: 'error',
          text: isConflict(error)
            ? `"${bucket.name}" still contains objects. Delete them first.`
            : `Could not delete "${bucket.name}": ${messageOf(error)}`,
        },
      });
    },
    onSettled: () => {
      void invalidate();
    },
  });

  return (
    <section aria-labelledby="buckets-heading">
      {notice ? (
        <NoticeBanner notice={notice} onDismiss={() => patchBucketUi({ notice: null })} />
      ) : null}

      <div className="mb-3 flex items-center justify-between gap-3">
        <div className="flex items-center gap-2">
          <h2 id="buckets-heading" className="text-[0.9375rem] font-semibold text-ink">
            Buckets
          </h2>
          {buckets.length > 0 ? (
            <Badge tone="neutral" className="tabular">
              {buckets.length}
            </Badge>
          ) : null}
        </div>
        {canWrite && buckets.length > 0 ? (
          <CreateBucketButton orgSlug={orgSlug} onCreated={onOpen} />
        ) : null}
      </div>

      {buckets.length === 0 ? (
        <div className="panel">
          <EmptyState
            icon={<Database className="size-5" />}
            title="No buckets yet"
            description={
              canWrite
                ? 'Create a bucket to start uploading files into this workspace.'
                : 'Sign in to create a bucket.'
            }
            action={
              canWrite ? <CreateBucketButton orgSlug={orgSlug} onCreated={onOpen} /> : undefined
            }
          />
        </div>
      ) : (
        <div className="panel overflow-hidden">
          <TableWrap>
            <Table>
              <TableCaption>Buckets in this workspace</TableCaption>
              <TableHeader>
                <TableRow>
                  {/* Name takes the slack; the rest size to their content. */}
                  <TableHead className="w-full">Name</TableHead>
                  <TableHead className="w-px text-right">Objects</TableHead>
                  <TableHead className="hidden w-px sm:table-cell">Created</TableHead>
                  <TableHead className="w-px text-right">
                    <span className="sr-only">Actions</span>
                  </TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {buckets.map((bucket) => (
                  <TableRow key={bucket.id} pending={pending === bucket.name}>
                    <TableCell flush>
                      <button type="button" onClick={() => onOpen(bucket.name)}>
                        <Database className="size-3.5 shrink-0 text-ink-faint" aria-hidden="true" />
                        <span className="truncate font-medium">{bucket.name}</span>
                      </button>
                    </TableCell>
                    <TableCell className="tabular text-right text-ink-soft">
                      {bucket.objectCount.toLocaleString()}
                    </TableCell>
                    <TableCell className="hidden whitespace-nowrap text-ink-soft sm:table-cell">
                      {formatDate(bucket.createdAt)}
                    </TableCell>
                    <TableCell>
                      <div className="flex items-center justify-end gap-1">
                        {/*
                          Names carry the bucket. Three rows each with a button
                          called just "Open" or "Delete" is ambiguous in a screen
                          reader's element list, where the row heading is not
                          read alongside the control.
                        */}
                        <Button
                          variant="ghost"
                          size="sm"
                          aria-label={`Open bucket ${bucket.name}`}
                          onClick={() => onOpen(bucket.name)}
                        >
                          Open
                        </Button>
                        {canWrite ? (
                          <Button
                            variant="quietDanger"
                            size="sm"
                            disabled={pending === bucket.name}
                            aria-label={`Delete bucket ${bucket.name}`}
                            onClick={() => patchBucketUi({ confirming: bucket })}
                          >
                            Delete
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
      )}

      {confirming ? (
        <ConfirmDialog
          title="Delete bucket"
          description="This cannot be undone."
          confirmLabel="Delete bucket"
          busy={pending === confirming.name}
          onCancel={() => patchBucketUi({ confirming: null })}
          onConfirm={() => deleteMutation.mutate(confirming)}
        >
          <p className="text-ink">
            Delete the bucket <strong className="font-semibold">{confirming.name}</strong>?
          </p>
          <p className="mt-2 text-[0.8125rem] text-ink-soft">
            The server refuses if the bucket still contains objects.
          </p>
        </ConfirmDialog>
      ) : null}
    </section>
  );
}

function CreateBucketButton({
  orgSlug,
  onCreated,
}: {
  orgSlug: string;
  onCreated: (name: string) => void;
}): React.JSX.Element {
  const open = useSelector(createOpenStore, (value) => value);
  const queryClient = useQueryClient();

  const createMutation = useMutation({
    mutationFn: async (name: string) => {
      const created = await api.createBucket(name);
      return created.name;
    },
    onSuccess: async (name) => {
      await queryClient.invalidateQueries({ queryKey: keys.bucketList(orgSlug) });
      createOpenStore.setState(() => false);
      onCreated(name);
    },
  });

  const form = useForm({
    defaultValues: { name: '' },
    onSubmit: async ({ value }) => {
      const trimmed = value.name.trim();
      if (!trimmed) return;
      await createMutation.mutateAsync(trimmed).catch(() => undefined);
    },
  });

  return (
    <>
      <Button
        variant="primary"
        size="sm"
        icon={<Plus />}
        onClick={() => createOpenStore.setState(() => true)}
      >
        New bucket
      </Button>

      <Dialog
        open={open}
        onOpenChange={(next) => createOpenStore.setState(() => next)}
        presentation="auto"
      >
        <DialogBackdrop />
        <DialogContent className="dialog-surface">
          <DialogTitle className="dialog-title">New bucket</DialogTitle>
          <DialogDescription className="dialog-description">
            Lowercase, 3–63 characters, no underscores.
          </DialogDescription>

          <form
            className="dialog-body"
            onSubmit={(event) => {
              event.preventDefault();
              void form.handleSubmit();
            }}
          >
            <form.Field name="name">
              {(field) => (
                <TextField
                  label="Bucket name"
                  hint="The server enforces its own naming rules and reports its message when a name is rejected."
                  error={createMutation.isError ? messageOf(createMutation.error) : null}
                >
                  <Input
                    type="text"
                    value={field.state.value}
                    onValueChange={(next) => field.handleChange(next)}
                    autoComplete="off"
                    spellCheck={false}
                    required
                  />
                </TextField>
              )}
            </form.Field>
            {/* A submit button inside the form so Enter works without a key handler. */}
            <button type="submit" className="sr-only" tabIndex={-1}>
              Create
            </button>
          </form>

          <div className="dialog-actions">
            <DialogClose render={<Button variant="ghost" size="sm" />}>Cancel</DialogClose>
            <Button
              variant="primary"
              size="sm"
              disabled={createMutation.isPending}
              onClick={() => void form.handleSubmit()}
            >
              {createMutation.isPending ? 'Creating…' : 'Create'}
            </Button>
          </div>
        </DialogContent>
      </Dialog>
    </>
  );
}

const isConflict = (error: unknown): boolean => {
  const status = statusOf(error);
  if (status === 409) return true;
  return messageOf(error).toLowerCase().includes('not empty');
};

const statusOf = (error: unknown): number | null => {
  if (typeof error !== 'object' || error === null) return null;
  if ('status' in error && typeof (error as { status?: unknown }).status === 'number') {
    return (error as { status: number }).status;
  }
  if ('data' in error) {
    const { data } = error as { data?: unknown };
    if (typeof data === 'object' && data !== null && 'status' in data) {
      const status = (data as { status?: unknown }).status;
      if (typeof status === 'number') return status;
    }
  }
  return null;
};

const messageOf = (error: unknown): string =>
  error instanceof Error ? error.message : 'Request failed';

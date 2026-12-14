/**
 * Modal surfaces, on `@ui-sdk/react`'s Dialog and Alert Dialog.
 *
 * ## Why Alert Dialog and not Dialog
 *
 * Every modal in this app asks a question that needs an explicit answer
 * ("Delete this object?"). Alert Dialog is the one that cannot be dismissed by
 * accident: it is always modal, an outside press never closes it, and Escape is
 * the only quiet exit. A Dialog would let a stray click outside the box dismiss
 * a destructive confirmation, which is exactly the wrong reflex to train.
 *
 * ## Pending is a property of the Close part, not of this component
 *
 * `AlertDialogClose` accepts an `action` that may return a Promise. While that
 * Promise runs the part gets `data-pending`, `aria-busy` and `aria-disabled`,
 * the dialog stays open, and a second press is ignored. So "Working…" is not
 * local state here — it is what the component already does, driven by the
 * caller's mutation. That is why `busy` is expressed as a disabled prop rather
 * than a label swap.
 */

import {
  AlertDialog,
  AlertDialogBackdrop,
  AlertDialogClose,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogTitle,
} from '@ui-sdk/react/alert-dialog';
import type { ReactNode } from 'react';
import { Button } from './button';

export interface ConfirmDialogProps {
  readonly open: boolean;
  readonly title: string;
  /** Announced under the title. Says what the action costs, not what it does. */
  readonly description?: string;
  readonly confirmLabel: string;
  readonly cancelLabel?: string;
  readonly busy?: boolean;
  readonly tone?: 'danger' | 'primary';
  readonly onCancel: () => void;
  readonly onConfirm: () => void;
  readonly children?: ReactNode;
}

/**
 * A question with two answers.
 *
 * `data-agent-confirm` marks the affirmative button so an automated client can
 * find it by role and name without guessing which of the two buttons it is.
 */
export function ConfirmDialog({
  open,
  title,
  description,
  confirmLabel,
  cancelLabel = 'Cancel',
  busy = false,
  tone = 'danger',
  onCancel,
  onConfirm,
  children,
}: ConfirmDialogProps): React.JSX.Element {
  return (
    <AlertDialog open={open} onOpenChange={(next) => (next ? undefined : onCancel())}>
      <AlertDialogBackdrop />
      <AlertDialogContent className="dialog-surface">
        <AlertDialogTitle className="dialog-title">{title}</AlertDialogTitle>
        {description ? (
          <AlertDialogDescription className="dialog-description">
            {description}
          </AlertDialogDescription>
        ) : null}

        <div className="dialog-body">{children}</div>

        <div className="dialog-actions">
          <AlertDialogClose
            render={<Button variant="ghost" disabled={busy} />}
            aria-label={cancelLabel}
          >
            {cancelLabel}
          </AlertDialogClose>
          <AlertDialogClose
            value="confirm"
            data-agent-confirm=""
            render={
              <Button
                variant={tone === 'danger' ? 'danger' : 'primary'}
                disabled={busy}
                onClick={onConfirm}
              />
            }
            aria-label={confirmLabel}
          >
            {busy ? 'Working…' : confirmLabel}
          </AlertDialogClose>
        </div>
      </AlertDialogContent>
    </AlertDialog>
  );
}

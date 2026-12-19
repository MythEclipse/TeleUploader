/**
 * Shared presentational pieces for the file manager.
 *
 * ## What belongs here
 *
 * Only what more than one feature draws and what holds no state of its own: a
 * notice, a breadcrumb, an empty state, a file glyph, the object table, the
 * confirmation dialog. Anything with a mutation lives in its own module — this
 * file would otherwise become the place every write goes through.
 *
 * ## Colours
 *
 * Every value resolves through a token from `index.css`, so the same markup is
 * correct in both themes. Icons come from `lucide-react` rather than emoji:
 * emoji render differently on every OS and carry no stroke weight that matches
 * the type.
 */

import {
  AlertDialog,
  AlertDialogBackdrop,
  AlertDialogClose,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogTitle,
} from '@ui-sdk/react/alert-dialog';
import {
  ArrowUpRight,
  Check,
  Copy,
  Download,
  Eye,
  FileArchive,
  FileAudio,
  FileCode,
  type File as FileIcon,
  FileImage,
  FileSpreadsheet,
  FileText,
  FileVideo,
  Folder,
  Trash2,
  TriangleAlert,
  X,
} from 'lucide-react';
import type { ReactNode } from 'react';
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
import { displayKey, displayPrefix, formatDate, formatSize } from './format';
import { mediaPreviewKind } from './media-preview';

export { displayKey, displayPrefix } from './format';

// ── Notices ─────────────────────────────────────────────────────────────────

/** A result banner. `error` is styled and announced as an alert. */
export interface Notice {
  readonly kind: 'ok' | 'error';
  readonly text: string;
}

/**
 * An inline result banner, not a toast.
 *
 * The distinction is deliberate. A toast reports something that already
 * happened and can be missed without consequence ("link copied"). This reports
 * the outcome of an action the page is still about — a failed delete, a bucket
 * that could not be created — and it has to stay legible while the user decides
 * what to do about it. Dismissing it is therefore explicit, and the banner is
 * `role="alert"` when it is bad news so it is announced on arrival.
 */
export function NoticeBanner({
  notice,
  onDismiss,
}: {
  notice: Notice;
  onDismiss: () => void;
}): React.JSX.Element {
  const isError = notice.kind === 'error';

  return (
    <div
      className={`callout ${isError ? 'callout--danger' : 'callout--success'} mb-4`}
      role={isError ? 'alert' : 'status'}
    >
      {isError ? <TriangleAlert aria-hidden="true" /> : <Check aria-hidden="true" />}
      <span className="min-w-0 flex-1 break-words">{notice.text}</span>
      <button
        type="button"
        onClick={onDismiss}
        aria-label="Dismiss message"
        className="-my-0.5 -mr-1.5 shrink-0 rounded p-1 opacity-70 transition-opacity hover:opacity-100"
      >
        <X className="size-3.5" aria-hidden="true" />
      </button>
    </div>
  );
}

// ── Empty state ─────────────────────────────────────────────────────────────

export function EmptyState({
  icon,
  artwork,
  title,
  description,
  action,
}: {
  icon?: ReactNode;
  artwork?: ReactNode;
  title: string;
  description?: string;
  action?: ReactNode;
}): React.JSX.Element {
  return (
    <div className="flex flex-col items-center justify-center px-6 py-14 text-center">
      {artwork ? (
        <div className="tu-pixel-frame mb-4 inline-flex overflow-hidden p-1.5">{artwork}</div>
      ) : icon ? (
        <div className="mb-3 flex size-11 items-center justify-center rounded-full border border-hairline bg-panel-inset text-ink-faint">
          {icon}
        </div>
      ) : null}
      <h3 className="text-sm font-semibold text-ink">{title}</h3>
      {description ? (
        <p className="mt-1 max-w-sm text-[0.8125rem] leading-relaxed text-ink-soft">
          {description}
        </p>
      ) : null}
      {action ? <div className="mt-4">{action}</div> : null}
    </div>
  );
}

// ── Breadcrumb ──────────────────────────────────────────────────────────────

/**
 * The prefix trail above a listing.
 *
 * Renders nothing at the bucket root: a trail whose only segment repeats the
 * heading directly above it costs a row of vertical space to say nothing.
 */
export function Breadcrumb({
  bucket,
  prefix,
  onNavigate,
}: {
  bucket: string;
  prefix: string;
  onNavigate: (prefix: string) => void;
}): React.JSX.Element | null {
  const parts = prefix.split('/').filter(Boolean);
  if (parts.length === 0) return null;

  const segments: { label: string; prefix: string }[] = [{ label: bucket, prefix: '' }];
  let accumulated = '';
  for (const part of parts) {
    accumulated += `${part}/`;
    segments.push({ label: part, prefix: accumulated });
  }

  return (
    <nav aria-label="Object key prefix" className="mb-3">
      <ol className="flex flex-wrap items-center gap-0.5 text-[0.8125rem]">
        {segments.map((segment, index) => {
          const last = index === segments.length - 1;
          return (
            <li key={segment.prefix || 'bucket'} className="flex items-center gap-0.5">
              {last ? (
                <span aria-current="page" className="px-1.5 py-1 font-medium text-ink">
                  {segment.label}
                </span>
              ) : (
                <>
                  <button
                    type="button"
                    onClick={() => onNavigate(segment.prefix)}
                    className="rounded px-1.5 py-1 text-ink-soft transition-colors hover:bg-panel-hover hover:text-ink"
                  >
                    {segment.label}
                  </button>
                  <span aria-hidden="true" className="text-ink-faint">
                    /
                  </span>
                </>
              )}
            </li>
          );
        })}
      </ol>
    </nav>
  );
}

// ── File type icon ──────────────────────────────────────────────────────────

/**
 * A tinted glyph chosen from the MIME type, so a column of rows scans by kind.
 *
 * These hues are literal rather than tokens on purpose: they are categorical,
 * not semantic. "Video" is not "danger", it is simply a different hue. Keeping
 * them out of the token set stops someone re-pointing `--danger` at a red that
 * happens to be the video colour.
 */
const ICON_BY_PREFIX: readonly { match: string; icon: typeof FileIcon; tone: string }[] = [
  { match: 'image/', icon: FileImage, tone: 'text-[oklch(0.6_0.16_300)]' },
  { match: 'video/', icon: FileVideo, tone: 'text-[oklch(0.6_0.17_20)]' },
  { match: 'audio/', icon: FileAudio, tone: 'text-[oklch(0.62_0.14_330)]' },
  { match: 'text/csv', icon: FileSpreadsheet, tone: 'text-[oklch(0.58_0.13_155)]' },
  { match: 'application/pdf', icon: FileText, tone: 'text-[oklch(0.58_0.18_25)]' },
  { match: 'application/zip', icon: FileArchive, tone: 'text-[oklch(0.62_0.13_75)]' },
  { match: 'application/json', icon: FileCode, tone: 'text-[oklch(0.6_0.14_200)]' },
];

export function FileTypeIcon({
  mimeType,
  className,
}: {
  mimeType: string;
  className?: string;
}): React.JSX.Element {
  const match = ICON_BY_PREFIX.find((entry) => mimeType.startsWith(entry.match));
  const Icon = match?.icon ?? FileText;

  return (
    <span
      className={[
        'flex size-8 shrink-0 items-center justify-center rounded-lg border border-hairline bg-panel-inset',
        className,
      ]
        .filter(Boolean)
        .join(' ')}
      aria-hidden="true"
    >
      <Icon className={['size-4', match?.tone ?? 'text-ink-soft'].join(' ')} />
    </span>
  );
}

// ── Confirm dialog ──────────────────────────────────────────────────────────

export interface ConfirmDialogProps {
  readonly title: string;
  /** Says what the action costs, not what it does. The title already says that. */
  readonly description?: string;
  readonly confirmLabel: string;
  readonly busy: boolean;
  readonly tone?: 'danger' | 'primary';
  readonly onCancel: () => void;
  readonly onConfirm: () => void;
  readonly children?: ReactNode;
}

/**
 * A question with two answers, on ui-sdk's Alert Dialog.
 *
 * Alert Dialog rather than Dialog because every use here is destructive: it is
 * always modal, an outside press never dismisses it, and Escape is the only
 * quiet exit. A plain dialog would let a stray click outside the box throw away
 * a confirmation the user was halfway through reading.
 *
 * The confirm part carries `data-agent-confirm`, so an automated client finds
 * it by role and name instead of guessing which of the two buttons it is.
 */
export function ConfirmDialog({
  title,
  description,
  confirmLabel,
  busy,
  tone = 'danger',
  onCancel,
  onConfirm,
  children,
}: ConfirmDialogProps): React.JSX.Element {
  return (
    <AlertDialog open={true} onOpenChange={(next) => (next ? undefined : onCancel())}>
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
            render={<Button variant="ghost" size="sm" disabled={busy} />}
            aria-label="Cancel"
          >
            Cancel
          </AlertDialogClose>
          <AlertDialogClose
            value="confirm"
            data-agent-confirm=""
            render={
              <Button
                variant={tone === 'danger' ? 'danger' : 'primary'}
                size="sm"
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

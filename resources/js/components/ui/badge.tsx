/**
 * Badge — a small status pill.
 *
 * Deliberately not a ui-sdk component: ui-sdk covers things with behaviour
 * (a state machine, a popup, a focus contract), and a pill has none. It is a
 * span with a look, so it is a span with a look.
 */

import type { HTMLAttributes } from 'react';

export type BadgeTone = 'neutral' | 'brand' | 'success' | 'warning' | 'danger' | 'outline';

const TONE_CLASS: Record<BadgeTone, string> = {
  neutral: 'badge--neutral',
  brand: 'badge--brand',
  success: 'badge--success',
  warning: 'badge--warning',
  danger: 'badge--danger',
  outline: 'badge--outline',
};

export interface BadgeProps extends HTMLAttributes<HTMLSpanElement> {
  readonly tone?: BadgeTone;
}

export function Badge({ tone = 'neutral', className, ...props }: BadgeProps): React.JSX.Element {
  return (
    <span className={['badge', TONE_CLASS[tone], className].filter(Boolean).join(' ')} {...props} />
  );
}

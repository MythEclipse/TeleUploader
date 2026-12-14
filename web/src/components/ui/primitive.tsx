/**
 * Progress, on `@ui-sdk/react`'s Progress.
 *
 * ## Why the composed version and not a div with a width
 *
 * ui-sdk's Progress exposes `role="progressbar"` with `aria-valuenow`,
 * `aria-valuemin` and `aria-valuemax`, plus `data-complete` and
 * `data-indeterminate` for styling the two states that actually look different.
 * A hand-rolled bar reproduces the visual and forgets the role, which is how
 * the previous version shipped a bar assistive tech skipped entirely.
 *
 * ## The label
 *
 * `label` names the bar. It is rendered visibly by `ProgressLabel`, so the
 * caller does not need an `aria-label` on the root as well.
 */

import {
  ProgressIndicator,
  ProgressLabel,
  ProgressTrack,
  ProgressValue,
  Progress as UiProgress,
} from '@ui-sdk/react/progress';

export type ProgressTone = 'brand' | 'success' | 'danger';

export interface ProgressProps {
  /** 0–100. Clamped by the component; out-of-range input reads as the nearest bound. */
  readonly value: number;
  /** Names the bar. Required — a bar with no name is announced as "progress bar, 40%". */
  readonly label: string;
  readonly tone?: ProgressTone;
  /** Shows the percentage next to the label. Off for a bar inside a row that already says it. */
  readonly showValue?: boolean;
  /**
   * Keeps the label for assistive tech only. For a bar inside a row that already
   * shows the file name and phase, a visible label would repeat the line above.
   */
  readonly hideLabel?: boolean;
  readonly className?: string;
}

const TONE_CLASS: Record<ProgressTone, string> = {
  brand: '',
  success: 'progress--success',
  danger: 'progress--danger',
};

export function Progress({
  value,
  label,
  tone = 'brand',
  showValue = false,
  hideLabel = false,
  className,
}: ProgressProps): React.JSX.Element {
  const clamped = Math.min(100, Math.max(0, value));

  return (
    <UiProgress
      value={clamped}
      className={['progress', TONE_CLASS[tone], className].filter(Boolean).join(' ')}
    >
      <div className={hideLabel && !showValue ? 'sr-only' : 'progress-head'}>
        <ProgressLabel className="progress-label">{label}</ProgressLabel>
        {showValue ? <ProgressValue className="progress-value" /> : null}
      </div>
      <ProgressTrack className="progress-track">
        <ProgressIndicator className="progress-indicator" />
      </ProgressTrack>
    </UiProgress>
  );
}

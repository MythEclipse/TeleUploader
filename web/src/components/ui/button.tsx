/**
 * Button — a thin skin over `@ui-sdk/react`'s Button.
 *
 * ## Why wrap it at all
 *
 * ui-sdk's Button carries the behaviour that matters: a Promise returned from
 * `onClick` makes it pending (aria-busy, presses ignored, focus kept), and
 * `render` turns it into a link without losing any of that. What it does not
 * carry is a look — components ship unstyled. This module supplies the look as
 * a class in the `components` layer (see `index.css`), so the call site stays a
 * word (`variant="primary"`) instead of a pile of utilities, while a one-off
 * utility on the element still wins over it.
 *
 * ## Icon-only buttons
 *
 * A glyph carries no accessible name, so an icon-only button needs an
 * `aria-label`. That is a convention the call sites follow rather than
 * something this type can enforce without splitting it in two.
 */

import { Button as UiButton } from '@ui-sdk/react/button';
import type { ComponentProps, ReactNode } from 'react';

type UiButtonProps = ComponentProps<typeof UiButton>;

export type ButtonVariant = 'secondary' | 'primary' | 'ghost' | 'danger' | 'quietDanger';
export type ButtonSize = 'md' | 'sm' | 'icon' | 'iconSm';

const VARIANT_CLASS: Record<ButtonVariant, string> = {
  secondary: '',
  primary: 'btn--solid',
  ghost: 'btn--ghost',
  danger: 'btn--danger',
  quietDanger: 'btn--quiet-danger',
};

const SIZE_CLASS: Record<ButtonSize, string> = {
  md: '',
  sm: 'btn--sm',
  icon: 'btn--icon',
  iconSm: 'btn--icon-sm',
};

export interface ButtonProps extends Omit<UiButtonProps, 'children'> {
  readonly variant?: ButtonVariant;
  readonly size?: ButtonSize;
  /** Rendered before the label. Decorative — the button still needs its own name. */
  readonly icon?: ReactNode;
  readonly children?: ReactNode;
}

export function Button({
  variant = 'secondary',
  size = 'md',
  icon,
  className,
  children,
  ...props
}: ButtonProps): React.JSX.Element {
  const classes = ['btn', VARIANT_CLASS[variant], SIZE_CLASS[size], className]
    .filter(Boolean)
    .join(' ');

  return (
    <UiButton className={classes} {...props}>
      {icon}
      {children}
    </UiButton>
  );
}

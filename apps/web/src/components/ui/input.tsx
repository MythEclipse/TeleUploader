/**
 * Text controls and their labels, on `@ui-sdk/react`'s Input and Field.
 *
 * ## Why Field instead of `htmlFor`
 *
 * The old primitive wired a label to a control with a hand-written `htmlFor`
 * and a matching `id`. That works until a caller forgets the pair, and then the
 * label silently names nothing. Field's parts connect themselves: the label
 * names the control with `aria-labelledby`, the description and any error
 * describe it with `aria-describedby`, and an invalid control gets
 * `aria-invalid`. So the caller passes no ids at all, and there is no pair to
 * get wrong.
 */

import { FieldDescription, FieldLabel, Field as UiField } from '@ui-sdk/react/field';
import { InputClear, InputGroup, Input as UiInput } from '@ui-sdk/react/input';
import type { ComponentProps, ReactNode } from 'react';

export type InputProps = ComponentProps<typeof UiInput>;

/** A native `<input>`, wired to the Field it sits in. */
export function Input({ className, ...props }: InputProps): React.JSX.Element {
  return <UiInput className={['w-full', className].filter(Boolean).join(' ')} {...props} />;
}

export interface TextFieldProps {
  readonly label: string;
  /** Helper text under the control. Replaced by `error` when there is one. */
  readonly hint?: string;
  readonly error?: string | null;
  readonly name?: string;
  readonly disabled?: boolean;
  readonly invalid?: boolean;
  readonly children: ReactNode;
  readonly className?: string;
}

/**
 * Label + control + hint/error.
 *
 * `invalid` is passed through to Field rather than left to the browser so a
 * server-side rejection shows as a field error immediately, instead of waiting
 * for a submit that will never validate locally.
 */
export function TextField({
  label,
  hint,
  error,
  name,
  disabled,
  invalid,
  children,
  className,
}: TextFieldProps): React.JSX.Element {
  return (
    <UiField
      name={name}
      disabled={disabled}
      invalid={error ? true : invalid}
      className={['field', className].filter(Boolean).join(' ')}
    >
      <FieldLabel className="field-label">{label}</FieldLabel>
      {children}
      {error ? (
        <p className="field-hint text-danger">{error}</p>
      ) : hint ? (
        <FieldDescription className="field-hint">{hint}</FieldDescription>
      ) : null}
    </UiField>
  );
}

export { InputClear, InputGroup };

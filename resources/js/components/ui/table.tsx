/**
 * Table parts.
 *
 * There is no ui-sdk table, and there should not be: a table is already an
 * accessibility pattern the browser implements, and re-exposing it as a
 * component tree only invents a second set of names for `<tr>` and `<th>`.
 * These wrappers exist to keep one look in one place (`.data-table` in
 * `index.css`) and to force `scope="col"` on header cells, which is the one
 * attribute that is easy to omit and expensive to omit.
 */

import type { HTMLAttributes, TdHTMLAttributes, ThHTMLAttributes } from 'react';

export interface TableProps extends HTMLAttributes<HTMLTableElement> {}

export function Table({ className, ...props }: TableProps): React.JSX.Element {
  return <table className={['data-table', className].filter(Boolean).join(' ')} {...props} />;
}

/** Scroll container: keeps a wide table inside its panel instead of the page. */
export function TableWrap({
  className,
  ...props
}: HTMLAttributes<HTMLDivElement>): React.JSX.Element {
  return <div className={['overflow-x-auto', className].filter(Boolean).join(' ')} {...props} />;
}

export function TableHeader({
  className,
  ...props
}: HTMLAttributes<HTMLTableSectionElement>): React.JSX.Element {
  return <thead className={className} {...props} />;
}

export function TableBody({
  className,
  ...props
}: HTMLAttributes<HTMLTableSectionElement>): React.JSX.Element {
  return <tbody className={className} {...props} />;
}

export interface TableRowProps extends HTMLAttributes<HTMLTableRowElement> {
  /** Dims the row while a mutation against it is in flight. */
  readonly pending?: boolean;
}

export function TableRow({ className, pending, ...props }: TableRowProps): React.JSX.Element {
  return <tr data-pending={pending ? '' : undefined} className={className} {...props} />;
}

export interface TableHeadProps extends ThHTMLAttributes<HTMLTableCellElement> {}

export function TableHead({ className, ...props }: TableHeadProps): React.JSX.Element {
  return <th scope="col" className={className} {...props} />;
}

export interface TableCellProps extends TdHTMLAttributes<HTMLTableCellElement> {
  /**
   * Drops the cell's padding so a link or button inside it can fill the whole
   * cell. Without this the hit area floats inside the row instead of spanning
   * it, which is both a smaller target and a visible misalignment.
   */
  readonly flush?: boolean;
}

export function TableCell({ className, flush, ...props }: TableCellProps): React.JSX.Element {
  return <td data-flush={flush ? '' : undefined} className={className} {...props} />;
}

export function TableCaption({
  className,
  ...props
}: HTMLAttributes<HTMLTableCaptionElement>): React.JSX.Element {
  return <caption className={['sr-only', className].filter(Boolean).join(' ')} {...props} />;
}

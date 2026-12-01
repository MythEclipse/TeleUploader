/** Organization switcher — a compact select that stays out of the way for single-org accounts. */

import { useNavigate } from '@tanstack/react-router';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@ui-sdk/react/select';
import { Building2 } from 'lucide-react';
import { useActiveOrganization, useAuthState, useOrganizations } from '../auth-store';

export const OrgSwitcher = (): React.JSX.Element | null => {
  const auth = useAuthState();
  const organizations = useOrganizations();
  const active = useActiveOrganization();
  const navigate = useNavigate();

  if (auth.kind !== 'signed-in') return null;

  if (organizations.length === 0 || !active) {
    return (
      <span
        className="hidden items-center gap-1.5 rounded-lg border border-hairline px-2.5 py-1 text-xs text-ink-faint sm:inline-flex"
        title="No workspace is available for this account"
      >
        <Building2 className="size-3" aria-hidden="true" />
        No workspace
      </span>
    );
  }

  // One organization is the common case: a select with one option reads as
  // clutter, so show the name as a label and only render a control when there
  // is a choice to make.
  if (organizations.length === 1) {
    return (
      <span
        className="hidden max-w-40 items-center gap-1.5 truncate rounded-lg border border-hairline px-2.5 py-1 text-xs font-medium text-ink-soft sm:inline-flex"
        title={active.name}
      >
        <Building2 className="size-3 shrink-0" aria-hidden="true" />
        <span className="truncate">{active.name}</span>
      </span>
    );
  }

  return (
    <Select
      value={active.slug}
      items={organizations.map((org) => ({ value: org.slug, label: org.name }))}
      onValueChange={(slug) => {
        if (!slug) return;
        void navigate({ to: '/$orgSlug/dashboard', params: { orgSlug: slug } });
      }}
    >
      <SelectTrigger aria-label="Switch organization" className="hidden h-8 max-w-48 sm:flex">
        <Building2 className="size-3.5 shrink-0 text-ink-faint" aria-hidden="true" />
        <SelectValue />
      </SelectTrigger>
      <SelectContent className="popup-surface">
        {organizations.map((org) => (
          <SelectItem key={org.id} value={org.slug} className="popup-item">
            {org.name}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
};

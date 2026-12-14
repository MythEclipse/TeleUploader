/** Sign in / sign out / account identity — the session gating in the top bar. */

import { useRouterState } from '@tanstack/react-router';
import { useSelector } from '@tanstack/react-store';
import { Store } from '@tanstack/store';
import { LogOut } from 'lucide-react';
import { Badge } from '../../components/ui/badge';
import { Button } from '../../components/ui/button';
import { logout, useAuthState, useCanWrite, useShouldOfferLogin } from '../auth-store';
import { AppLink } from './AppLink';

const LOGIN_HREF = '/login';

const signingOutStore = new Store(false);

const accountLabel = (name: string, email: string): string => {
  if (name.trim().length > 0) return name;
  const localPart = email.split('@')[0];
  return localPart && localPart.length > 0 ? localPart : email;
};

/** First letter of the display name, for the avatar fallback. */
const initialOf = (label: string): string => label.trim().charAt(0).toUpperCase() || '?';

export const AuthControls = (): React.JSX.Element => {
  const state = useAuthState();
  const canWrite = useCanWrite();
  const offerLogin = useShouldOfferLogin();
  const signingOut = useSelector(signingOutStore, (value) => value);
  /*
   * The header's Sign in is suppressed on /login itself. Two identical filled
   * buttons on one screen — the header's and the card's "Continue with Google" —
   * split the hierarchy and make the visitor compare them instead of pressing
   * the one that explains what happens next.
   */
  const onLoginPage = useRouterState({ select: (s) => s.location.pathname === LOGIN_HREF });

  if (state.kind === 'unknown') {
    return (
      <span
        className="skeleton inline-block size-6 rounded-full"
        role="status"
        aria-label="Checking session"
      />
    );
  }

  const label = state.kind === 'signed-in' ? accountLabel(state.name, state.email) : '';

  return (
    <>
      {state.kind === 'signed-in' ? (
        <div className="flex items-center gap-1.5" title={state.email}>
          {state.avatarUrl ? (
            <img
              className="size-6 rounded-full border border-hairline object-cover"
              src={state.avatarUrl}
              alt=""
              width={24}
              height={24}
              referrerPolicy="no-referrer"
            />
          ) : (
            <span
              className="flex size-6 items-center justify-center rounded-full bg-brand-soft text-[0.6875rem] font-semibold text-brand"
              aria-hidden="true"
            >
              {initialOf(label)}
            </span>
          )}
          <span className="hidden max-w-32 truncate text-[0.8125rem] font-medium text-ink sm:inline">
            {label}
          </span>
        </div>
      ) : null}

      {/*
        Only for a signed-in account that cannot write — a member with no
        workspace. A signed-out visitor is not "read-only": they have no
        identity to be restricted, and on the public home they can in fact
        upload, so the badge contradicted the page it sat above.
      */}
      {state.kind === 'signed-in' && !canWrite ? <Badge tone="outline">read-only</Badge> : null}

      {offerLogin && !onLoginPage ? (
        <Button variant="primary" size="sm" render={<AppLink to={LOGIN_HREF} />}>
          Sign in
        </Button>
      ) : null}

      {state.kind === 'signed-in' ? (
        <Button
          variant="ghost"
          size="iconSm"
          disabled={signingOut}
          aria-label="Sign out"
          title="Sign out — revokes this session on the server"
          icon={<LogOut />}
          onClick={() => {
            signingOutStore.setState(() => true);
            void logout()
              .catch(() => undefined)
              .finally(() => {
                signingOutStore.setState(() => false);
                window.location.assign(LOGIN_HREF);
              });
          }}
        />
      ) : null}
    </>
  );
};

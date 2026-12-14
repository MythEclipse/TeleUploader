/** `/login` — the sign-in page. */

import { createFileRoute, useNavigate } from '@tanstack/react-router';
import { ArrowRight, CloudOff, LogIn, ShieldCheck } from 'lucide-react';
import { Button } from '../components/ui/button';
import { refreshAuth, useAuthState } from '../lib/auth-store';

export interface LoginSearch {
  redirect: string;
}

export const Route = createFileRoute('/login')({
  validateSearch: (search: Record<string, unknown>): LoginSearch => ({
    redirect: normaliseRedirect(search.redirect),
  }),

  beforeLoad: async () => {
    await refreshAuth({ force: true });
  },

  component: LoginRoute,
});

function normaliseRedirect(value: unknown): string {
  if (typeof value !== 'string' || !value.startsWith('/')) return '';
  if (value.startsWith('//')) return '';
  return value;
}

/** The centred card every login state shares. */
function AuthCard({ children }: { children: React.ReactNode }): React.JSX.Element {
  return (
    <div className="mx-auto flex min-h-[calc(100dvh-3.5rem)] max-w-md flex-col justify-center px-4 py-12">
      <div className="panel p-7 shadow-float">{children}</div>
    </div>
  );
}

/** A tone-matched glyph above the heading. */
function AuthGlyph({
  tone,
  icon,
}: {
  tone: 'brand' | 'danger' | 'success' | 'warning';
  icon: React.ReactNode;
}): React.JSX.Element {
  const toneClass = {
    brand: 'bg-brand text-brand-ink',
    danger: 'bg-danger-soft text-danger',
    success: 'bg-success-soft text-success',
    warning: 'bg-warning-soft text-warning',
  }[tone];

  return (
    <div className={`mb-3 flex size-10 items-center justify-center rounded-lg ${toneClass}`}>
      {icon}
    </div>
  );
}

function LoginRoute(): React.JSX.Element {
  const state = useAuthState();
  const { redirect } = Route.useSearch();
  const navigate = useNavigate();

  if (state.kind === 'unknown') {
    return (
      <AuthCard>
        <AuthGlyph tone="danger" icon={<CloudOff className="size-5" aria-hidden="true" />} />
        <h1 className="text-lg font-semibold text-ink">Cannot reach the server</h1>
        <p className="mt-1.5 text-[0.8125rem] leading-relaxed text-ink-soft">
          The session check failed, so sign-in cannot start. This is a network or deployment
          problem, not a problem with your account.
        </p>
        <Button
          variant="primary"
          className="mt-5 w-full"
          onClick={() => {
            void refreshAuth({ force: true });
          }}
        >
          Try again
        </Button>
      </AuthCard>
    );
  }

  if (state.kind === 'signed-in') {
    return (
      <AuthCard>
        <AuthGlyph tone="success" icon={<ShieldCheck className="size-5" aria-hidden="true" />} />
        <h1 className="text-lg font-semibold text-ink">Already signed in</h1>
        <p className="mt-1.5 text-[0.8125rem] leading-relaxed text-ink-soft">
          You are signed in as{' '}
          <strong className="font-medium text-ink">{state.email || state.userId}</strong>.
        </p>
        <Button
          variant="primary"
          className="mt-5 w-full"
          icon={<ArrowRight className="order-2" />}
          onClick={() => {
            void navigate({ to: redirect || '/' });
          }}
        >
          Go to your files
        </Button>
      </AuthCard>
    );
  }

  if (!state.googleEnabled) {
    return (
      <AuthCard>
        <AuthGlyph tone="warning" icon={<CloudOff className="size-5" aria-hidden="true" />} />
        <h1 className="text-lg font-semibold text-ink">Sign-in is not configured</h1>
        <p className="mt-1.5 text-[0.8125rem] leading-relaxed text-ink-soft">
          This deployment has no Google OAuth credentials, so it cannot sign anyone in. An
          administrator needs to set <code className="code-chip">GOOGLE_CLIENT_ID</code> and{' '}
          <code className="code-chip">GOOGLE_CLIENT_SECRET</code> and restart the service.
        </p>
      </AuthCard>
    );
  }

  const target = redirect || '/';
  const startHref = `/api/v1/auth/google/start?redirect=${encodeURIComponent(target)}`;

  return (
    <AuthCard>
      <AuthGlyph tone="brand" icon={<LogIn className="size-5" aria-hidden="true" />} />
      <h1 className="text-lg font-semibold text-ink">Sign in to TeleUploader</h1>
      <p className="mt-1.5 text-[0.8125rem] leading-relaxed text-ink-soft">
        Every account gets its own workspace, its own buckets and its own S3 credentials. Nobody
        else can see your files.
      </p>

      {/*
        A full-document navigation, not a client route: the OAuth start endpoint
        sets a cookie and 302s to Google, which a client transition cannot do.
        So it stays an anchor — rendered through Button so it keeps the look.
      */}
      <Button
        variant="primary"
        className="mt-5 w-full"
        render={<a href={startHref} />}
        icon={<ArrowRight className="order-2" />}
      >
        Continue with Google
      </Button>

      <p className="mt-4 text-xs leading-relaxed text-ink-faint">
        You will be redirected to Google and back. Only your email, display name and avatar are
        stored.
      </p>
    </AuthCard>
  );
}

export default Route;

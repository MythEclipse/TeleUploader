/**
 * Root route: document shell, error boundary, 404 boundary.
 */

import type { QueryClient } from '@tanstack/react-query';
import { createRootRouteWithContext } from '@tanstack/react-router';
import { ArrowLeft, Cloud, RotateCw, TriangleAlert } from 'lucide-react';
import { Button } from '../components/ui/button';
import { refreshAuth } from '../lib/auth';
import { ApiError } from '../lib/client';
import { AppLink } from '../lib/layout/AppLink';
import { AppShell } from '../lib/layout/AppShell';
import NotFound from '../lib/layout/NotFound';

export interface RouterContext {
  readonly queryClient: QueryClient;
}

const describeError = (error: unknown): string => {
  if (error instanceof ApiError) return `${error.status}: ${error.message}`;
  if (error instanceof Error) return error.message || 'Unknown error';
  if (typeof error === 'string' && error) return error;
  return 'Unknown error';
};

/**
 * Boundary UI. Renders outside `AppShell` (a route error replaces the whole
 * subtree), so it supplies its own page chrome and background.
 */
const ErrorState = ({ error, reset }: { error: unknown; reset: () => void }): React.JSX.Element => (
  <div className="flex min-h-dvh flex-col bg-canvas" role="alert">
    <div className="mx-auto flex w-full max-w-md flex-1 flex-col justify-center px-4 py-16">
      <div className="mb-4 flex size-11 items-center justify-center rounded-xl bg-danger-soft text-danger">
        <TriangleAlert className="size-5" aria-hidden="true" />
      </div>
      <h1 className="text-lg font-semibold text-ink">Something went wrong</h1>
      <p className="mt-1.5 text-[0.8125rem] leading-relaxed text-ink-soft">
        This page could not be rendered. The details are below.
      </p>
      <pre className="mt-4 max-h-40 overflow-auto rounded-lg border border-hairline bg-panel-inset px-3 py-2 font-mono text-xs leading-relaxed text-danger">
        {describeError(error)}
      </pre>
      <div className="mt-5 flex flex-wrap gap-2">
        <Button variant="primary" onClick={reset} icon={<RotateCw />}>
          Try again
        </Button>
        <Button render={<AppLink to="/" />} icon={<ArrowLeft />}>
          Back to files
        </Button>
      </div>
    </div>
  </div>
);

export const Route = createRootRouteWithContext<RouterContext>()({
  /**
   * Probes the session once, for every route.
   *
   * The guards on `_authenticated` and `/login` probe too, but the public home
   * is under neither — without this the header's account slot stayed a skeleton
   * forever on the one page a signed-out visitor lands on first.
   */
  beforeLoad: async () => {
    await refreshAuth();
  },
  component: RootComponent,
  errorComponent: ({ error, reset }) => <ErrorState error={error} reset={reset} />,
  notFoundComponent: () => (
    <div className="flex min-h-dvh flex-col bg-canvas">
      <header className="border-b border-hairline">
        <div className="mx-auto flex h-14 max-w-7xl items-center px-4 sm:px-6">
          <AppLink to="/" className="flex items-center gap-2 font-semibold text-ink">
            <span className="flex size-7 items-center justify-center rounded-lg bg-brand text-brand-ink">
              <Cloud className="size-4" aria-hidden="true" />
            </span>
            TeleUploader
          </AppLink>
        </div>
      </header>
      <main className="flex-1">
        <NotFound
          title="Page not found"
          detail="That address does not match any page in this app."
        />
      </main>
    </div>
  ),
});

function RootComponent(): React.JSX.Element {
  return <AppShell />;
}

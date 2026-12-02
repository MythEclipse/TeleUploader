/** Public home — / — file showcase + public files table. */

import { useQuery } from '@tanstack/react-query';
import { createFileRoute, Link } from '@tanstack/react-router';
import { ArrowRight, Files, ShieldCheck, Zap } from 'lucide-react';
import { Button } from '../components/ui/button';
import { useAuthState } from '../lib/auth-store';
import { PublicFileTable } from '../lib/public-file-table';
import { publicFilesQuery } from '../lib/queries';
import { QuickUpload } from '../lib/quick-upload';

export interface HomeSearch {
  cursor?: string;
}

export const Route = createFileRoute('/')({
  validateSearch: (search: Record<string, unknown>): HomeSearch => ({
    cursor: typeof search.cursor === 'string' ? search.cursor : undefined,
  }),

  beforeLoad: async ({ context, search }) => {
    await context.queryClient.ensureQueryData(publicFilesQuery(search.cursor));
  },

  component: PublicHomeRoute,
});

/** The three claims under the hero. Static copy, so it lives outside the render. */
const PILLARS = [
  {
    icon: ShieldCheck,
    title: 'Private by default',
    body: 'Each workspace gets its own buckets and its own keys.',
  },
  {
    icon: Zap,
    title: 'S3-compatible',
    body: 'Point aws-cli, rclone or a registry client straight at it.',
  },
  {
    icon: Files,
    title: 'Direct links',
    body: 'Every file has a stable URL you can share or script against.',
  },
] as const;

function PublicHomeRoute(): React.JSX.Element {
  const { cursor } = Route.useSearch();
  const auth = useAuthState();
  const query = useQuery(publicFilesQuery(cursor));
  const data = query.data;
  const files = data?.files ?? [];

  const error = query.error instanceof Error ? query.error.message : null;
  const signedOut = auth.kind !== 'signed-in';

  return (
    <div className="mx-auto max-w-5xl px-4 pb-16 sm:px-6">
      <section className="relative isolate overflow-hidden pt-14 pb-8 sm:pt-20 sm:pb-10">
        <div className="absolute inset-0 -z-10 bg-grid opacity-50" aria-hidden="true" />

        <div className="mx-auto max-w-2xl text-center">
          <span className="inline-flex items-center gap-1.5 rounded-full border border-hairline bg-panel px-2.5 py-1 text-xs font-medium text-ink-soft shadow-panel">
            <ShieldCheck className="size-3 text-brand" aria-hidden="true" />
            Files served straight from Telegram storage
          </span>

          <h1 className="text-gradient mt-4 text-3xl font-bold tracking-tight sm:text-4xl">
            Public file explorer
          </h1>
          <p className="mx-auto mt-3 max-w-xl text-pretty text-[0.9375rem] leading-relaxed text-ink-soft">
            Browse and download files shared publicly through this deployment. Every file is
            addressable by a direct link — no account needed.
          </p>

          <QuickUpload />

          {signedOut ? (
            <div className="mt-6 flex flex-wrap items-center justify-center gap-2">
              <Button
                size="md"
                render={<Link to="/login" search={{ redirect: '' }} />}
                icon={<ArrowRight className="order-2" />}
              >
                Sign in with Google
              </Button>
              <span className="text-[0.8125rem] text-ink-soft">
                to get private buckets and S3 credentials
              </span>
            </div>
          ) : null}
        </div>
      </section>

      {error ? (
        <p className="callout callout--danger mt-8" role="alert">
          {error}
        </p>
      ) : null}

      <section aria-labelledby="public-files-heading" className="mt-4 sm:mt-6">
        <div className="mb-3 flex items-center justify-between gap-3">
          <h2
            id="public-files-heading"
            className="flex items-center gap-2 text-[0.9375rem] font-semibold text-ink"
          >
            <Files className="size-4 text-ink-faint" aria-hidden="true" />
            Public files
          </h2>
          <span className="text-[0.8125rem] text-ink-soft tabular">
            {files.length} {files.length === 1 ? 'file' : 'files'}
          </span>
        </div>

        <div className="panel overflow-hidden">
          <PublicFileTable files={files} loading={query.isPending} />

          {data?.next_cursor ? (
            <div className="flex justify-end border-t border-hairline bg-panel-inset px-4 py-3">
              <Button
                render={<Link to="/" search={{ cursor: data.next_cursor }} />}
                icon={<ArrowRight className="order-2" />}
              >
                Next page
              </Button>
            </div>
          ) : null}
        </div>
      </section>

      {signedOut ? (
        <section className="mt-10 grid gap-3 sm:grid-cols-3">
          {PILLARS.map((item) => (
            <div key={item.title} className="panel p-4">
              <item.icon className="size-4 text-brand" aria-hidden="true" />
              <h3 className="mt-2 text-[0.8125rem] font-semibold text-ink">{item.title}</h3>
              <p className="mt-0.5 text-[0.8125rem] leading-relaxed text-ink-soft">{item.body}</p>
            </div>
          ))}
        </section>
      ) : null}
    </div>
  );
}

export default Route;

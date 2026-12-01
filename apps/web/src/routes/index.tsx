/** Public home — / — file showcase + public files table. */

import { useQuery } from '@tanstack/react-query';
import { createFileRoute, Link } from '@tanstack/react-router';
import { ArrowRight, Copy, Download, Files, ShieldCheck, Zap } from 'lucide-react';
import { Button } from '../components/ui/button';
import {
  Table,
  TableBody,
  TableCaption,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  TableWrap,
} from '../components/ui/table';
import { useAuthState } from '../lib/auth-store';
import { EmptyState, FileTypeIcon } from '../lib/components';
import { formatDate, formatMime, formatSize } from '../lib/format';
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
          {query.isPending ? (
            <div className="space-y-2 p-3" aria-hidden="true">
              {[0, 1, 2].map((row) => (
                <div key={row} className="flex items-center gap-3 px-1 py-2.5">
                  <div className="skeleton size-8 rounded-lg" />
                  <div className="skeleton h-3 w-1/3" />
                  <div className="skeleton ml-auto h-3 w-16" />
                </div>
              ))}
            </div>
          ) : files.length === 0 ? (
            <EmptyState
              icon={<Files className="size-5" />}
              title="No public files yet"
              description="Nothing has been shared publicly on this deployment."
            />
          ) : (
            <TableWrap>
              <Table>
                <TableCaption>Publicly shared files</TableCaption>
                <TableHeader>
                  <TableRow>
                    {/*
                      Widths are declared, not left to the browser. With every
                      cell auto-sized the name column — the one that actually
                      needs the room — collapsed to its smallest truncated
                      width while Size and Shared took 200px+ each for four
                      characters. `w-full` on the name plus `w-px` on the rest
                      gives the name every spare pixel and shrinks the others to
                      their content.
                    */}
                    <TableHead className="w-full">Name</TableHead>
                    <TableHead className="w-px text-right">Size</TableHead>
                    <TableHead className="hidden w-px sm:table-cell">Type</TableHead>
                    <TableHead className="hidden w-px sm:table-cell">Shared</TableHead>
                    <TableHead className="w-px text-right">
                      <span className="sr-only">Actions</span>
                    </TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {files.map((file) => (
                    <TableRow key={file.public_id}>
                      <TableCell className="max-w-0">
                        <div className="flex items-center gap-3">
                          <FileTypeIcon mimeType={file.mime_type} />
                          <span className="truncate font-medium text-ink" title={file.file_name}>
                            {file.file_name}
                          </span>
                        </div>
                      </TableCell>
                      <TableCell className="tabular whitespace-nowrap text-right text-ink-soft">
                        {formatSize(file.size_bytes)}
                      </TableCell>
                      <TableCell className="hidden whitespace-nowrap text-ink-soft sm:table-cell">
                        {/*
                          The MIME type, NOT `file_type`.
                          `file_type` is the Telegram send classification
                          (`document`, `photo`, `video`, …) and it is `document`
                          for almost every upload now that GIFs and images are
                          deliberately sent as documents so Telegram stops
                          re-encoding them. Showing it here made every row read
                          "document", which tells the user nothing. The MIME type
                          is what actually distinguishes a GIF from a PDF.
                        */}
                        {formatMime(file.mime_type)}
                      </TableCell>
                      <TableCell className="hidden whitespace-nowrap text-ink-soft sm:table-cell">
                        {formatDate(file.created_at)}
                      </TableCell>
                      <TableCell>
                        <div className="flex items-center justify-end gap-0.5">
                          <Button
                            variant="ghost"
                            size="iconSm"
                            onClick={() => {
                              void navigator.clipboard.writeText(file.download_url);
                            }}
                            aria-label={`Copy link for ${file.file_name}`}
                            title="Copy direct link"
                            icon={<Copy />}
                          />
                          <Button
                            variant="ghost"
                            size="iconSm"
                            render={
                              <a
                                href={file.download_url}
                                target="_blank"
                                rel="noreferrer"
                                download={file.file_name}
                              />
                            }
                            aria-label={`Download ${file.file_name}`}
                            title="Download"
                            icon={<Download />}
                          />
                        </div>
                      </TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            </TableWrap>
          )}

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

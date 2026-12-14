/** Dashboard route — storage totals, buckets table, S3 access, credentials. */

import { useQuery } from '@tanstack/react-query';
import { createFileRoute, Link } from '@tanstack/react-router';
import { ArrowRight, Boxes, Database, HardDrive, Server } from 'lucide-react';
import { Button } from '../../../components/ui/button';
import {
  Table,
  TableBody,
  TableCaption,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  TableWrap,
} from '../../../components/ui/table';
import { useCanWrite } from '../../../lib/auth-store';
import { CredentialsPanel } from '../../../lib/credentials-panel';
import { formatSize } from '../../../lib/format';
import { storageEndpointQuery, storageUsageQuery } from '../../../lib/queries';

const DEFAULT_REGION = 'us-east-1';

export const Route = createFileRoute('/_authenticated/$orgSlug/dashboard')({
  beforeLoad: async ({ context }) => {
    await Promise.all([
      context.queryClient.ensureQueryData(storageUsageQuery({ orgSlug: '' })),
      context.queryClient.ensureQueryData(storageEndpointQuery({ orgSlug: '' })),
    ]);
  },
  component: DashboardRoute,
});

/** One of the three headline numbers. */
function Stat({
  icon,
  label,
  value,
  hint,
}: {
  icon: React.ReactNode;
  label: string;
  value: string;
  hint?: string;
}): React.JSX.Element {
  return (
    <div className="panel p-4">
      <div className="flex items-center gap-1.5 text-ink-soft">
        {icon}
        <span className="text-xs font-medium">{label}</span>
      </div>
      <p className="tabular mt-2 text-2xl font-semibold tracking-tight text-ink">{value}</p>
      {hint ? <p className="mt-0.5 text-xs text-ink-faint">{hint}</p> : null}
    </div>
  );
}

/** A read-only key/value row for the S3 connection settings. */
function SettingRow({
  label,
  children,
}: {
  label: string;
  children: React.ReactNode;
}): React.JSX.Element {
  return (
    <div className="flex flex-col gap-1 px-4 py-3 sm:flex-row sm:items-center sm:gap-4">
      <dt className="w-28 shrink-0 text-[0.8125rem] font-medium text-ink">{label}</dt>
      <dd className="min-w-0 flex-1 text-[0.8125rem] text-ink-soft">{children}</dd>
    </div>
  );
}

function DashboardRoute(): React.JSX.Element {
  const { orgSlug } = Route.useRouteContext();
  const canWrite = useCanWrite();

  const usage = useQuery(storageUsageQuery({ orgSlug }));
  const endpoint = useQuery(storageEndpointQuery({ orgSlug }));

  const totalBytes = usage.data?.organization.bytes ?? 0;
  const totalObjects = usage.data?.organization.objects ?? 0;
  const perBucket = usage.data?.buckets ?? [];

  const usageError = usage.error instanceof Error ? usage.error.message : null;

  return (
    <div className="mx-auto max-w-7xl space-y-8 px-4 py-6 sm:px-6">
      <section aria-label="Storage totals">
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
          <Stat
            icon={<HardDrive className="size-3.5" aria-hidden="true" />}
            label="Total storage"
            value={formatSize(totalBytes)}
            hint="Across every bucket in this workspace"
          />
          <Stat
            icon={<Boxes className="size-3.5" aria-hidden="true" />}
            label="Objects"
            value={totalObjects.toLocaleString()}
            hint="Live objects, deleted rows excluded"
          />
          <Stat
            icon={<Database className="size-3.5" aria-hidden="true" />}
            label="Buckets"
            value={perBucket.length.toLocaleString()}
            hint="S3 buckets owned by this workspace"
          />
        </div>
      </section>

      {usageError ? (
        <p className="callout callout--danger" role="alert">
          Could not read storage usage: {usageError}
        </p>
      ) : null}

      <section aria-labelledby="dashboard-buckets">
        <div className="mb-3">
          <h2 id="dashboard-buckets" className="text-[0.9375rem] font-semibold text-ink">
            Storage per bucket
          </h2>
        </div>

        {perBucket.length > 0 ? (
          <div className="panel overflow-hidden">
            <TableWrap>
              <Table>
                <TableCaption>Storage per bucket</TableCaption>
                <TableHeader>
                  <TableRow>
                    {/* Same rule as the public table: the name column takes the
                        slack, the numeric columns shrink to their content. */}
                    <TableHead className="w-full">Bucket</TableHead>
                    <TableHead className="w-px text-right">Objects</TableHead>
                    <TableHead className="w-px text-right">Size</TableHead>
                    <TableHead className="w-px text-right">
                      <span className="sr-only">Actions</span>
                    </TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {perBucket.map((row) => (
                    <TableRow key={row.id}>
                      <TableCell className="font-medium text-ink">{row.name}</TableCell>
                      <TableCell className="tabular text-right text-ink-soft">
                        {row.objects.toLocaleString()}
                      </TableCell>
                      <TableCell className="tabular text-right text-ink-soft">
                        {formatSize(row.bytes)}
                      </TableCell>
                      <TableCell>
                        <div className="flex justify-end">
                          <Button
                            variant="ghost"
                            size="sm"
                            render={
                              <Link
                                to="/$orgSlug/$bucketName"
                                params={{ orgSlug, bucketName: row.name }}
                                search={{ prefix: '' }}
                              />
                            }
                            icon={<ArrowRight className="order-2" />}
                          >
                            Open
                          </Button>
                        </div>
                      </TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            </TableWrap>
          </div>
        ) : (
          <div className="panel px-4 py-10 text-center">
            <p className="text-[0.8125rem] text-ink-soft">
              No buckets yet — create one from the bucket page to see usage here.
            </p>
          </div>
        )}
      </section>

      <section aria-labelledby="dashboard-s3">
        <div className="mb-3">
          <h2
            id="dashboard-s3"
            className="flex items-center gap-2 text-[0.9375rem] font-semibold text-ink"
          >
            <Server className="size-4 text-ink-faint" aria-hidden="true" />
            S3 access
          </h2>
          <p className="mt-0.5 max-w-2xl text-[0.8125rem] leading-relaxed text-ink-soft">
            Point <code className="code-chip">aws-cli</code>,{' '}
            <code className="code-chip">rclone</code> or the Docker registry client at these values.
            Credentials are per workspace, so one workspace's keys cannot reach another's buckets.
          </p>
        </div>

        <div className="panel overflow-hidden">
          <dl className="divide-y divide-hairline">
            <SettingRow label="Endpoint">
              {endpoint.isError ? (
                <span className="text-danger">
                  unavailable —{' '}
                  {endpoint.error instanceof Error ? endpoint.error.message : 'unknown error'}
                </span>
              ) : (
                <code className="code-chip">{endpoint.data?.endpoint ?? '…'}</code>
              )}
            </SettingRow>
            <SettingRow label="Region">
              <code className="code-chip">{endpoint.data?.region ?? DEFAULT_REGION}</code>{' '}
              <span className="text-ink-faint">
                (the deployment's default; the API does not report a region)
              </span>
            </SettingRow>
            <SettingRow label="Addressing">
              Path-style. Bucket names are the first key segment.
            </SettingRow>
          </dl>
        </div>
      </section>

      <CredentialsPanel orgSlug={orgSlug} canWrite={canWrite} />
    </div>
  );
}

export default Route;

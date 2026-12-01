/**
 * 404 body, shared by the routes whose loaders return `null` for a missing
 * bucket/org rather than throwing.
 */

import { ArrowLeft, FileQuestion } from 'lucide-react';
import { Button } from '../../components/ui/button';
import { AppLink } from './AppLink';

const NotFound = ({
  title = 'Not found',
  detail,
}: {
  title?: string;
  detail?: string;
}): React.JSX.Element => (
  <div className="mx-auto flex min-h-[60vh] max-w-md flex-col items-center justify-center px-4 text-center">
    <div className="mb-4 flex size-12 items-center justify-center rounded-full border border-hairline bg-panel-inset text-ink-faint">
      <FileQuestion className="size-5" aria-hidden="true" />
    </div>
    <h2 className="text-base font-semibold text-ink">{title}</h2>
    {detail ? (
      <p className="mt-1.5 max-w-sm text-[0.8125rem] leading-relaxed text-ink-soft">{detail}</p>
    ) : null}
    <Button className="mt-5" render={<AppLink to="/" />} icon={<ArrowLeft />}>
      Back to files
    </Button>
  </div>
);

export default NotFound;

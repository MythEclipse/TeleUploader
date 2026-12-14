/**
 * The one-time display of a freshly issued S3 secret.
 *
 * ## Why this is not a toast
 *
 * The secret is readable exactly once — the server stores no recoverable copy, so a value
 * that scrolls away or auto-dismisses is a key the user must revoke and reissue. This block
 * therefore has no timer and no dismiss-on-navigate: it stays until the visitor says they
 * have saved it, and the acknowledgement is a real button rather than a corner ✕.
 *
 * ## Why the env block is the primary affordance
 *
 * Pasting four lines into an S3 client is the actual task; reading a 30-character secret off
 * the screen and retyping it is not. "Copy as env vars" is the first button, and the two
 * values also have their own copy buttons for the case where only one is needed.
 *
 * ## Why the secret is masked by default
 *
 * A secret on screen in a shared office or on a screen-share is a leak. It starts hidden,
 * reveals on request, and the reveal is a per-value toggle rather than a global one so the
 * access key — which is not sensitive — can stay visible the whole time.
 */

import { Check, Copy, Eye, EyeOff, TriangleAlert } from 'lucide-react';
import { useState } from 'react';

import { Button } from '@/components/ui/button';
import { envBlock } from '@/lib/credentials-panel';
import type { IssuedCredential, StorageEndpoint } from '@/lib/types';

export interface IssuedCredentialNoticeProps {
    readonly credential: IssuedCredential;
    readonly endpoint: StorageEndpoint;
    /** Called once the visitor confirms the secret is saved. */
    readonly onDismiss: () => void;
}

export function IssuedCredentialNotice({
    credential,
    endpoint,
    onDismiss,
}: IssuedCredentialNoticeProps): React.JSX.Element {
    const [revealed, setRevealed] = useState(false);
    const [copied, setCopied] = useState<string | null>(null);
    const [failed, setFailed] = useState(false);

    const copy = (text: string, label: string): void => {
        void navigator.clipboard.writeText(text).then(
            () => {
                setCopied(label);
                setFailed(false);
                window.setTimeout(() => setCopied((current) => (current === label ? null : current)), 2000);
            },
            () => setFailed(true),
        );
    };

    const block = envBlock(endpoint, credential.accessKey, credential.secretKey);

    return (
        <section
            /*
              The fill is the SOLID `warning-soft`, not a translucent tint.

              Measured in dark mode: `bg-warning-soft/40` composited to 1.11:1 against the
              canvas, so the block had no edge at all and read as a smudge — the one panel on
              the page that most needs to be noticed. The solid token is 2.4:1 there and 3.4:1
              in light, a visible card in both themes. The border stays, at a strength that
              survives either background, because the border carries the "this is an alert"
              signal once the fill is subtle.
            */
            className="panel mb-6 border-warning/50 bg-warning-soft"
            aria-labelledby="issued-credential-title"
            role="region"
        >
            <div className="flex items-start gap-3 border-b border-warning/30 px-4 py-3">
                <span className="mt-0.5 flex size-7 shrink-0 items-center justify-center rounded-full bg-warning/15 text-warning">
                    <TriangleAlert className="size-4" aria-hidden="true" />
                </span>
                <div className="min-w-0 flex-1">
                    <h2 id="issued-credential-title" className="text-sm font-semibold text-ink">
                        Save this secret now
                    </h2>
                    <p className="mt-0.5 text-[0.8125rem] leading-relaxed text-ink-soft">
                        It is shown once and cannot be recovered. If you lose it, revoke the key and
                        issue another.
                    </p>
                </div>
            </div>

            <div className="space-y-3 px-4 py-3">
                <SecretRow
                    label="Access key"
                    value={credential.accessKey}
                    sensitive={false}
                    revealed={revealed}
                    copied={copied === 'Access key'}
                    onReveal={() => setRevealed(true)}
                    onCopy={() => copy(credential.accessKey, 'Access key')}
                />
                <SecretRow
                    label="Secret key"
                    value={credential.secretKey}
                    sensitive
                    revealed={revealed}
                    copied={copied === 'Secret key'}
                    onReveal={() => setRevealed((current) => !current)}
                    onCopy={() => copy(credential.secretKey, 'Secret key')}
                />

                {failed ? (
                    <p className="text-xs text-danger" role="alert">
                        Clipboard unavailable — select the value and copy it manually.
                    </p>
                ) : null}

                <div className="flex flex-wrap items-center gap-2 border-t border-warning/30 pt-3">
                    {/*
                      The dismiss is a real button, not bare text.

                      It is the action that makes the secret unrecoverable, so it has to look
                      clickable and it must not be mistaken for a helper line. `secondary`
                      gives it a border without competing with the copy action beside it.
                    */}
                    <Button variant="primary" size="sm" icon={<Copy className="size-3.5" />} onClick={() => copy(block, 'Env block')}>
                        {copied === 'Env block' ? 'Copied' : 'Copy as env vars'}
                    </Button>
                    <Button variant="secondary" size="sm" onClick={onDismiss}>
                        I have saved it
                    </Button>
                </div>
            </div>
        </section>
    );
}

/** One labelled value, masked when sensitive and not revealed. */
function SecretRow({
    label,
    value,
    sensitive,
    revealed,
    copied,
    onReveal,
    onCopy,
}: {
    label: string;
    value: string;
    sensitive: boolean;
    revealed: boolean;
    copied: boolean;
    onReveal: () => void;
    onCopy: () => void;
}): React.JSX.Element {
    const hidden = sensitive && !revealed;

    return (
        /*
          A grid, not a flex row, so both values end at the same x.

          As a flex row the two lines had different widths — measured 1058px for the access
          key and 1022px for the secret — because only the secret carries a reveal button, so
          it had one more 28px control eating the field. Two fields that are the same kind of
          thing and do not line up read as broken, and the shorter one is the important one.
          Fixed tracks for the label and the action cluster mean the field takes whatever is
          left, identically, whether or not a reveal button is present.

          Below `sm` the label moves above the value. Side by side on a phone the label took
          5.5rem and the two action buttons another 4rem out of 358px, leaving the field 156px
          — measured — where a real 40-character secret needs every pixel it can get.
        */
        <div className="grid grid-cols-1 items-center gap-1 sm:grid-cols-[5.5rem_minmax(0,1fr)_4rem] sm:gap-2">
            <span className="text-xs text-ink-faint">{label}</span>
            <code className="truncate rounded-md border border-hairline bg-panel px-2 py-1 font-mono text-xs text-ink">
                {hidden ? '•'.repeat(Math.min(value.length, 32)) : value}
            </code>
            <span className="flex items-center justify-end gap-0.5">
                {sensitive ? (
                    <Button
                        variant="ghost"
                        size="iconSm"
                        aria-label={hidden ? `Reveal ${label}` : `Hide ${label}`}
                        title={hidden ? 'Reveal' : 'Hide'}
                        onClick={onReveal}
                        icon={hidden ? <Eye /> : <EyeOff />}
                    >
                        <span className="sr-only">{hidden ? 'Reveal' : 'Hide'}</span>
                    </Button>
                ) : null}
                <Button
                    variant="ghost"
                    size="iconSm"
                    aria-label={`Copy ${label}`}
                    title="Copy"
                    onClick={onCopy}
                    icon={copied ? <Check /> : <Copy />}
                >
                    <span className="sr-only">Copy</span>
                </Button>
            </span>
        </div>
    );
}

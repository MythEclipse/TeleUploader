/**
 * `GET /login` — sign in.
 *
 * The sign-in button is an anchor, not a form submit. Starting OAuth means setting a state
 * cookie and redirecting to Google, and a client-side POST could not do either: the browser
 * has to follow the redirect itself.
 */

import { Head, usePage } from '@inertiajs/react';

import { BrandMark } from '@/components/brand-mark';
import { Button } from '@/components/ui/button';
import type { SharedProps } from '@/lib/types';

export interface LoginProps {
    readonly googleEnabled: boolean;
}

export default function Login({ googleEnabled }: LoginProps): React.JSX.Element {
    const { appName } = usePage<SharedProps>().props;

    return (
        <>
            <Head title="Sign In" />

            <div className="flex min-h-[70dvh] items-center justify-center px-4">
                <div className="panel w-full max-w-sm overflow-hidden">
                    <div className="tu-pixel-grid border-b border-hairline px-6 py-6 text-center">
                        <div className="mb-3 inline-flex">
                            <BrandMark size="lg" />
                        </div>
                        <p className="font-mono text-[0.6875rem] font-semibold uppercase tracking-widest text-brand">
                            {appName}
                        </p>
                        <h1 className="mt-1 text-base font-semibold tracking-tight text-ink">
                            Sign in
                        </h1>
                        <p className="mt-1 text-xs text-ink-soft">
                            Manage storage buckets, usage, and S3 access keys.
                        </p>
                    </div>

                    <div className="p-6">
                        {googleEnabled ? (
                            <Button
                                variant="primary"
                                className="w-full justify-center"
                                render={<a href="/auth/google" />}
                            >
                                Continue with Google
                            </Button>
                        ) : (
                            <p className="text-sm text-ink-soft">
                                Sign-in is not configured on this deployment. Set the Google OAuth
                                client id and secret to enable it.
                            </p>
                        )}
                    </div>
                </div>
            </div>
        </>
    );
}

/**
 * `GET /login` — sign in.
 *
 * The sign-in button is an anchor, not a form submit. Starting OAuth means setting a state
 * cookie and redirecting to Google, and a client-side POST could not do either: the browser
 * has to follow the redirect itself.
 */

import { Head } from '@inertiajs/react';
import { Cloud } from 'lucide-react';

import { Button } from '@/components/ui/button';

export interface LoginProps {
    readonly googleEnabled: boolean;
}

export default function Login({ googleEnabled }: LoginProps): React.JSX.Element {
    return (
        <>
            <Head title="Sign in" />

            <div className="flex min-h-[70dvh] items-center justify-center px-4">
                <div className="panel w-full max-w-sm p-6">
                    <div className="mb-5 flex items-center gap-2">
                        <span className="flex size-8 items-center justify-center rounded-lg bg-brand text-brand-ink">
                            <Cloud className="size-4" aria-hidden="true" />
                        </span>
                        <h1 className="text-base font-semibold tracking-tight text-ink">Sign in</h1>
                    </div>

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
        </>
    );
}

import '../css/app.css';
import { createInertiaApp, router } from '@inertiajs/react';
import type { ComponentType } from 'react';

import { Shell } from '@/lib/layout/Shell';

void createInertiaApp({
    serverHead: true,
    progress: {
        color: '#7c5cff',
    },

    /**
     * Wrap each page rather than the whole app.
     *
     * `withApp` renders outside the Inertia component, so a layout placed there cannot call
     * `usePage()` — it throws "usePage must be used within the Inertia component" and nothing
     * mounts at all. Wrapping inside `resolve` puts the shell where the page context exists,
     * and because every page resolves through here, no page can forget it.
     */
    resolve(name) {
        const pages = import.meta.glob('./pages/*.tsx') as Record<
            string,
            () => Promise<{ default: ComponentType<Record<string, unknown>> }>
        >;

        const load = pages[`./pages/${name}.tsx`];
        if (!load) throw new Error(`Page not found: ${name}`);

        // Each page stays its own chunk: wrapping in the shell does not require importing
        // every page into the entry bundle.
        return load().then((module) => {
            const Page = module.default;
            return function PageWithShell(props: Record<string, unknown>) {
                return (
                    <Shell>
                        <Page {...props} />
                    </Shell>
                );
            };
        });
    },
});

if (import.meta.env.DEV && typeof document !== 'undefined') {
    document.addEventListener('laravel:restarted', (event) => {
        event.preventDefault();
        router.reload();
    });
}

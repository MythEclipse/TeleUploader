import '../css/app.css';
import { createInertiaApp, router } from '@inertiajs/react';
import type { ComponentType } from 'react';

import { Shell } from '@/lib/layout/Shell';
import { startTheme } from '@/lib/theme';

// Start the theme store before the app mounts.
//
// The class itself is already on `<html>` — the inline script in `app.html` put it there
// before first paint, which is the only way to avoid a flash. What this call adds is the
// store: without it `themeStore` sits at its `light`/`system` defaults, so the toggle's icon
// and label disagree with the page (a dark page offering "Switch to dark theme") and an OS
// preference change never reaches the document. The two mechanisms share one storage key;
// `theme.ts` documents the split.
startTheme();

void createInertiaApp({
    serverHead: true,
    title: (title) => {
        const brand =
            document.querySelector('meta[name="application-name"]')?.getAttribute('content') ||
            'TeleUploader';
        return title ? `${title} · ${brand}` : brand;
    },
    progress: {
        // The brand token as sRGB, so the loading bar matches the buttons under it. It was
        // `#7c5cff`, a violet that appears nowhere else in the palette.
        color: '#3451ca',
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

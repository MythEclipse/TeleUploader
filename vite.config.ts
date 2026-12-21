import path from 'node:path';
import inertia from '@inertiajs/vite';
import tailwindcss from '@tailwindcss/vite';
import react from '@vitejs/plugin-react';
import laravel from 'laravel-vite-plugin';
import { defineConfig } from 'vite';

export default defineConfig({
    plugins: [
        laravel({
            input: 'resources/js/app.tsx',
            refresh: ['resources/views/**'],
            // The Rust server serves plain HTTP; there is no TLS in front of it locally.
            detectTls: false,
        }),
        inertia(),
        react(),
        tailwindcss(),
    ],
    resolve: {
        alias: {
            '@': path.resolve(import.meta.dirname, './resources/js'),
        },
    },
    server: {
        // 127.0.0.1 rather than `localhost`: on hosts where localhost resolves to
        // ::1 only, readiness probes against http://127.0.0.1:5173 are refused.
        host: '127.0.0.1',
        // The app writes to storage/ and Cargo to target/: neither is a frontend change.
        watch: { ignored: ['**/storage/**', '**/target/**'] },
    },
});

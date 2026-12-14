import { QueryClientProvider } from '@tanstack/react-query';
import { RouterProvider } from '@tanstack/react-router';
import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { queryClient } from './lib/query';
import { startTheme } from './lib/theme';
import { router } from './router';
import './index.css';

// Before the first render: the class is already correct from `index.html`, this
// just syncs the store to it and subscribes to OS and cross-tab changes.
startTheme();

const container = document.getElementById('root');
if (!container) throw new Error('#root not found — index.html is missing the mount node');

createRoot(container).render(
  <StrictMode>
    <QueryClientProvider client={queryClient}>
      <RouterProvider router={router} />
    </QueryClientProvider>
  </StrictMode>,
);

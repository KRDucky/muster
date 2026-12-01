import { jsx as _jsx } from "react/jsx-runtime";
import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import '@/styles/global.css';
import { initContainer } from '@/services/container';
const qc = new QueryClient({ defaultOptions: { queries: { staleTime: 30_000, retry: 1, refetchOnWindowFocus: false } } });
/** Composition order: services → realtime/media bindings → React tree. */
async function boot() {
    await initContainer();
    // Imported after the container exists, because stores and panels resolve services lazily.
    const [{ App }, { bindRealtime }, { bindMediaEvents }] = await Promise.all([import('@/app/App'), import('@/app/realtime'), import('@/stores/sessionStore')]);
    bindRealtime(qc);
    bindMediaEvents();
    createRoot(document.getElementById('root')).render(_jsx(StrictMode, { children: _jsx(QueryClientProvider, { client: qc, children: _jsx(App, {}) }) }));
}
void boot();

import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import '@/styles/global.css';
import { initContainer } from '@/services/container';

const qc = new QueryClient({ defaultOptions: { queries: { staleTime: 30_000, retry: 1, refetchOnWindowFocus: false } } });

/** Composition order: services → realtime/media/server bindings → React tree. */
async function boot() {
  await initContainer();
  // Imported after the container exists, because stores and panels resolve services lazily.
  const [{ App }, { bindRealtime }, { bindMediaEvents }, { bindServerEvents }] = await Promise.all([import('@/app/App'), import('@/app/realtime'), import('@/stores/sessionStore'), import('@/stores/serverStore')]);
  bindRealtime(qc);
  bindMediaEvents();
  bindServerEvents();
  const root = document.getElementById('root');
  if (!root) throw new Error('#root is missing from index.html');
  createRoot(root).render(
    <StrictMode>
      <QueryClientProvider client={qc}><App /></QueryClientProvider>
    </StrictMode>,
  );
}
void boot();

import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';
import { viteSingleFile } from 'vite-plugin-singlefile';
import { resolve } from 'node:path';

// `npm run build`          -> dist/ (index.html = client, admin.html = server admin)
// `npm run build:offline`  -> dist-offline/<page>.html, each one self-contained (JS, CSS, fonts inlined)
export default defineConfig(({ mode }) => {
  const offline = mode === 'offline';
  const page = process.env.PAGE || 'index';
  return {
    plugins: [react(), ...(offline ? [viteSingleFile()] : [])],
    server: { port: 5173 },
    build: offline
      ? { outDir: 'dist-offline', emptyOutDir: false, assetsInlineLimit: () => true, rollupOptions: { input: resolve(import.meta.dirname, page + '.html') } }
      : { rollupOptions: { input: { main: resolve(import.meta.dirname, 'index.html'), admin: resolve(import.meta.dirname, 'admin.html') } } },
  };
});

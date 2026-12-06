import { defineConfig, loadEnv } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

export default defineConfig(({ mode }) => {
  // The Otake the dev server talks to: `OTAKE_API=http://127.0.0.1:7922 npm run dev`.
  const api = loadEnv(mode, '.', 'OTAKE_').OTAKE_API ?? 'http://127.0.0.1:7878';
  return {
    plugins: [svelte()],
    base: '/',
    build: {
      outDir: 'dist',
      emptyOutDir: true,
      target: 'esnext',
    },
    server: {
      port: 5173,
      proxy: {
        '/api': { target: api, changeOrigin: false, ws: true },
      },
    },
  };
});

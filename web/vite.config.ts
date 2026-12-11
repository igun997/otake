/// <reference types="node" />
import { cpSync, createReadStream, statSync } from 'node:fs';
import { join, normalize, resolve } from 'node:path';
import { defineConfig, loadEnv, type Plugin } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

/**
 * The character maps and standard fonts pdf.js fetches by name while it reads a PDF that does
 * not carry its own: served under `/pdfjs/` by the dev server, and put beside the build.
 */
function pdfjsData(): Plugin {
  const from = resolve('node_modules/pdfjs-dist');
  const folders = ['cmaps', 'standard_fonts'];
  let out = resolve('dist');
  return {
    name: 'otake-pdfjs-data',
    configResolved(config) {
      out = resolve(config.root, config.build.outDir);
    },
    configureServer(server) {
      server.middlewares.use('/pdfjs', (request, response, next) => {
        const name = normalize(decodeURIComponent((request.url ?? '').split('?')[0] ?? '')).replace(/^[/\\]+/, '');
        const file = join(from, name);
        const known = folders.some((folder) => name.startsWith(`${folder}/`)) && file.startsWith(from);
        if (!known || !statSync(file, { throwIfNoEntry: false })?.isFile()) {
          next();
          return;
        }
        createReadStream(file).pipe(response);
      });
    },
    closeBundle() {
      for (const folder of folders) {
        cpSync(join(from, folder), join(out, 'pdfjs', folder), { recursive: true });
      }
    },
  };
}

export default defineConfig(({ mode }) => {
  // The Otake the dev server talks to: `OTAKE_API=http://127.0.0.1:7922 npm run dev`.
  const api = loadEnv(mode, '.', 'OTAKE_').OTAKE_API ?? 'http://127.0.0.1:7878';
  return {
    plugins: [svelte(), pdfjsData()],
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

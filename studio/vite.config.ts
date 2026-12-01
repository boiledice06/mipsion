import { svelte } from '@sveltejs/vite-plugin-svelte';
import { defineConfig } from 'vite';

export default defineConfig(({ mode }) => ({
  root: mode === 'technical-probe' ? 'probe' : '.',
  base: './',
  plugins: [svelte()],
  clearScreen: false,
  server: {
    host: '127.0.0.1',
    port: 1420,
    strictPort: true,
    watch: { ignored: ['**/src-tauri/**'] },
  },
  build: {
    manifest: true,
    rollupOptions: mode === 'technical-probe' ? undefined : { preserveEntrySignatures: 'strict', input: { workbench: 'index.html', 'studio-client': 'src/ipc/client.ts', 'editor-runtime': 'src/editor/runtime.ts' } },
    outDir: mode === 'technical-probe' ? '../dist-probe' : 'dist',
    emptyOutDir: true,
    target: process.env.TAURI_ENV_PLATFORM === 'windows' ? 'chrome105' : 'safari16',
    assetsInlineLimit: 0,
  },
  worker: { format: 'es' },
}));

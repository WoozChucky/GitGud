import { defineConfig } from 'vite';

// One classic script next to index.html, which Tauri embeds in the executable.
export default defineConfig({
  // Vite leaves process.env references untouched in library mode. The bundle
  // runs in a webview without Node globals, so select React's production build.
  define: { 'process.env.NODE_ENV': JSON.stringify('production') },
  publicDir: false,
  build: {
    outDir: 'app/frontend/generated',
    emptyOutDir: true,
    lib: {
      entry: 'app/ui/main.tsx',
      name: 'GitGudUI',
      formats: ['iife'],
      fileName: () => 'gitgud-ui.js',
      cssFileName: 'gitgud-ui',
    },
    sourcemap: true,
  },
  // The scripts in tools have tests of their own, for node --test.
  test: { environment: 'jsdom', include: ['app/ui/**/*.test.{ts,tsx}'] },
});

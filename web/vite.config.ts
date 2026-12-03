import { defineConfig } from 'vite';
import { resolve } from 'node:path';

// `npm run dev` proxies the API to the server (LAPTRACE_API, default http://localhost:8420).
export default defineConfig({
  build: {
    rollupOptions: {
      // overlay.html: the OBS browser-source HUD (#240), its own small bundle.
      input: { main: resolve(__dirname, 'index.html'), overlay: resolve(__dirname, 'overlay.html') },
    },
  },
  server: {
    proxy: {
      '/api': process.env.LAPTRACE_API ?? 'http://localhost:8420',
      '/ws': { target: process.env.LAPTRACE_API ?? 'http://localhost:8420', ws: true },
    },
  },
});

import { defineConfig, loadEnv } from 'vite';
import react from '@vitejs/plugin-react';
import tailwindcss from '@tailwindcss/vite';

export default defineConfig(({ mode }) => {
  const env = loadEnv(mode, '.', '');
  const backendTarget = env.KEEPIO_BACKEND_URL || 'http://127.0.0.1:8080';

  return {
    clearScreen: false,
    plugins: [react(), tailwindcss()],
    server: {
      port: 5173,
      strictPort: Boolean(env.TAURI_ENV_PLATFORM),
      proxy: {
        '/api': {
          target: backendTarget,
          changeOrigin: true,
          // Keep SSE streams open without proxy buffering or idle timeouts
          timeout: 0,
          proxyTimeout: 0,
        },
      },
    },
    preview: {
      port: 4173,
      proxy: {
        '/api': {
          target: backendTarget,
          changeOrigin: true,
          timeout: 0,
          proxyTimeout: 0,
        },
      },
    },
  };
});

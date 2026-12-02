import react from '@vitejs/plugin-react';
import { defineConfig } from 'vite';

export default defineConfig({
  plugins: [react()],
  // The desktop shell loads the dev server from this exact address.
  server: { port: 5173, strictPort: true },
  clearScreen: false,
  build: { target: 'es2022', chunkSizeWarningLimit: 900 },
});

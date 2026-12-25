import react from '@vitejs/plugin-react';
import { defineConfig } from 'vitest/config';

export default defineConfig({
  plugins: [react()],
  // Tauri expects the development server here, and prints its own messages.
  server: { port: 5173, strictPort: true },
  clearScreen: false,
  // The desktop window is an up-to-date Chromium on Windows and Safari 16.4 or later on macOS.
  build: { target: ['chrome120', 'safari16.4'], chunkSizeWarningLimit: 1024 },
});

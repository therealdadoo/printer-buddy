import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

export default defineConfig({
  plugins: [react()],
  server: { port: 5173, strictPort: true, proxy: { '/call': 'http://127.0.0.1:4650', '/film': 'http://127.0.0.1:4650', '/solid': 'http://127.0.0.1:4650' } },
  build: { target: 'es2022' },
});

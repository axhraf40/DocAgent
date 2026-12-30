import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
import tailwindcss from '@tailwindcss/vite'
import path from 'path'

// En développement, le serveur Rust (port 3000) répond aux adresses qui ne sont pas l'interface.
const server = 'http://localhost:3000'

export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: { alias: { '@': path.resolve(__dirname, './src') } },
  build: { chunkSizeWarningLimit: 2000 },
  server: { port: 5174, proxy: { '/api': server, '/auth': server, '/login': server, '/signup': server } },
})

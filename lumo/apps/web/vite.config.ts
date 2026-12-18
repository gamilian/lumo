import { defineConfig } from "vite";
import vue from "@vitejs/plugin-vue";
export default defineConfig({
  plugins: [vue()],
  build: { emptyOutDir: true },
  server: {
    host: "127.0.0.1",
    port: 5173,
    strictPort: true,
    // Pairing checks the browser-facing Host and Origin, including the Vite port.
    proxy: {
      "/api": {
        target: "http://127.0.0.1:8765",
        ws: true,
        changeOrigin: false,
      },
    },
  },
});

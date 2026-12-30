import { defineConfig } from "vite";
import { resolve } from "node:path";
export default defineConfig({ build: { rollupOptions: { input: { worker: resolve(__dirname, "src/worker.ts") } } } });

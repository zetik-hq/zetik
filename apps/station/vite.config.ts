import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

export default defineConfig({
  base: "/station/",
  plugins: [react(), tailwindcss()],
  server: {
    fs: {
      allow: ["../.."],
    },
    proxy: {
      "/api": "http://127.0.0.1:4175",
      "/healthz": "http://127.0.0.1:4175",
    },
  },
  build: {
    target: "es2023",
    sourcemap: false,
  },
});

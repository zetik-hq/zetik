import path from "node:path";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig, loadEnv, type Plugin } from "vite";
import { writePrerenderedPortalFiles } from "./src/prerender.js";
import { normalizeSiteOrigin } from "./src/seo-routes.js";

function staticSeoPrerenderPlugin(): Plugin {
  let outDir = "dist";
  let siteOrigin: string | null = null;

  return {
    name: "zetik-static-seo-prerender",
    apply: "build",
    configResolved(config) {
      outDir = path.resolve(config.root, config.build.outDir);
      const env = loadEnv(config.mode, config.envDir || config.root, "VITE_");
      siteOrigin = normalizeSiteOrigin(
        process.env["VITE_SITE_ORIGIN"] ?? env["VITE_SITE_ORIGIN"],
      );
    },
    closeBundle() {
      writePrerenderedPortalFiles(outDir, siteOrigin);
    },
  };
}

export default defineConfig({
  base: "/",
  plugins: [react(), tailwindcss(), staticSeoPrerenderPlugin()],
  worker: {
    format: "es",
  },
  server: {
    fs: {
      allow: ["../.."],
    },
  },
  build: {
    target: "es2023",
    sourcemap: false,
  },
});

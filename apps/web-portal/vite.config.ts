import fs from "node:fs";
import path from "node:path";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig, type Plugin } from "vite";
import {
  PORTAL_ROUTE_IDS,
  PORTAL_SEO_ROUTES,
  renderPrerenderedRouteHtml,
} from "./src/seo-routes.js";

function staticSeoPrerenderPlugin(): Plugin {
  let outDir = "dist";

  return {
    name: "zetik-static-seo-prerender",
    apply: "build",
    configResolved(config) {
      outDir = path.resolve(config.root, config.build.outDir);
    },
    closeBundle() {
      const rootIndexPath = path.join(outDir, "index.html");
      if (!fs.existsSync(rootIndexPath)) {
        return;
      }
      const templateHtml = fs.readFileSync(rootIndexPath, "utf8");

      for (const route of PORTAL_ROUTE_IDS) {
        const spec = PORTAL_SEO_ROUTES[route];

        for (const locale of ["en", "fr"] as const) {
          const subdir = locale === "en" ? spec.enOutSubdir : spec.frOutSubdir;
          const targetDir = subdir ? path.join(outDir, subdir) : outDir;
          fs.mkdirSync(targetDir, { recursive: true });

          const html = renderPrerenderedRouteHtml(templateHtml, route, locale);
          fs.writeFileSync(path.join(targetDir, "index.html"), html, "utf8");
        }
      }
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

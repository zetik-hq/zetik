import fs from "node:fs";
import path from "node:path";
import {
  PORTAL_ROUTE_IDS,
  PORTAL_SEO_ROUTES,
  renderPrerenderedRouteHtml,
  renderRobotsTxt,
  renderSitemapXml,
  resolvePrerenderedHtmlFile,
} from "./seo-routes.js";

/**
 * Writes static SEO-prerendered HTML files for all EN/FR portal routes into `outDir`
 * (plus `robots.txt` and `sitemap.xml` when `siteOrigin` is set).
 *
 * File paths follow `resolvePrerenderedHtmlFile` so Cloudflare Workers Static Assets
 * (`html_handling: "auto-trailing-slash"`) and `vite preview` both serve every canonical
 * route directly with HTTP 200 and zero trailing-slash redirects.
 */
export function writePrerenderedPortalFiles(outDir: string, siteOrigin: string | null): void {
  const rootIndexPath = path.join(outDir, "index.html");
  if (!fs.existsSync(rootIndexPath)) {
    return;
  }
  const templateHtml = fs.readFileSync(rootIndexPath, "utf8");

  for (const route of PORTAL_ROUTE_IDS) {
    const spec = PORTAL_SEO_ROUTES[route];

    for (const locale of ["en", "fr"] as const) {
      const canonicalPath = locale === "en" ? spec.enPath : spec.frPath;
      const targetFile = path.join(outDir, resolvePrerenderedHtmlFile(canonicalPath));
      fs.mkdirSync(path.dirname(targetFile), { recursive: true });

      const html = renderPrerenderedRouteHtml(templateHtml, route, locale, {
        siteOrigin,
      });
      fs.writeFileSync(targetFile, html, "utf8");
    }
  }

  if (siteOrigin) {
    fs.writeFileSync(path.join(outDir, "robots.txt"), renderRobotsTxt(siteOrigin), "utf8");
    fs.writeFileSync(path.join(outDir, "sitemap.xml"), renderSitemapXml(siteOrigin), "utf8");
  }
}

import starlight from "@astrojs/starlight";
import { defineConfig } from "astro/config";
import { redirects } from "./src/redirects.mjs";
import { sidebar } from "./src/sidebar.mjs";

const siteUrl = process.env.DOCS_SITE_URL?.trim() || undefined;

export default defineConfig({
  ...(siteUrl ? { site: siteUrl } : {}),
  trailingSlash: "always",
  redirects,
  integrations: [
    starlight({
      title: {
        en: "Zetik Docs",
        fr: "Documentation Zetik",
      },
      description:
        "Bilingual EN/FR industrial thermal labeling, GS1 Sunrise 2027, and Air-Gap printing documentation for Zetik.",
      defaultLocale: "root",
      locales: {
        root: {
          label: "English",
          lang: "en",
        },
        fr: {
          label: "Français",
          lang: "fr",
        },
      },
      logo: {
        src: "./src/assets/zetik-logo.svg",
        alt: "Zetik",
      },
      // Runs before <body> without persisting a default to localStorage so user choice stays explicit.
      // A one-shot MutationObserver re-applies dark default after Starlight's ThemeProvider runs in <head>.
      head: [
        {
          tag: "script",
          content: `(()=>{const a=()=>{try{const s=localStorage.getItem("starlight-theme")||localStorage.getItem("zetik.theme");const t=s==="light"?"light":"dark";document.documentElement.dataset.theme=t;document.documentElement.classList.toggle("dark",t==="dark");}catch{document.documentElement.dataset.theme="dark";document.documentElement.classList.add("dark");}};a();const o=new MutationObserver(()=>{o.disconnect();a();});o.observe(document.documentElement,{attributes:true,attributeFilter:["data-theme"]});document.addEventListener("DOMContentLoaded",()=>o.disconnect(),{once:true});})();`,
        },
      ],
      social: [
        {
          icon: "github",
          label: "GitHub",
          href: "https://github.com/zetik-hq/zetik",
        },
      ],
      components: {
        Header: "./src/components/overrides/Header.astro",
        Footer: "./src/components/overrides/Footer.astro",
        TableOfContents: "./src/components/overrides/TableOfContents.astro",
      },
      customCss: ["./src/styles/fonts.css", "./src/styles/zetik-starlight.css"],
      pagefind: true,
      sidebar,
    }),
  ],
});

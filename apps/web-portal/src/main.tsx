import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import type { Locale } from "@zetik/ui";
import { WebPortalApp } from "./App.js";
import { parsePortalLocation } from "./router.js";
import "./styles.css";

function detectPageLocale(): Locale {
  if (
    document.documentElement.lang.toLowerCase().startsWith("fr") ||
    parsePortalLocation(window.location.pathname).locale === "fr"
  ) {
    return "fr";
  }
  return "en";
}

const rootEl = document.getElementById("root");
if (rootEl) {
  const pageLocale = detectPageLocale();
  createRoot(rootEl).render(
    <StrictMode>
      <WebPortalApp initialLocale={pageLocale} />
    </StrictMode>,
  );
}

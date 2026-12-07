import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import type { Locale } from "@zetik/ui";
import { WebPortalApp } from "./App.js";
import "./styles.css";

function detectPageLocale(): Locale | undefined {
  if (
    document.documentElement.lang.toLowerCase().startsWith("fr") ||
    window.location.pathname.startsWith("/fr")
  ) {
    return "fr";
  }
  return undefined;
}

const rootEl = document.getElementById("root");
if (rootEl) {
  const pageLocale = detectPageLocale();
  createRoot(rootEl).render(
    <StrictMode>
      <WebPortalApp {...(pageLocale !== undefined ? { initialLocale: pageLocale } : {})} />
    </StrictMode>,
  );
}

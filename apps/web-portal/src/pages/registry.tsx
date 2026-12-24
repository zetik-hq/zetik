import type { ComponentType } from "react";
import type { PortalRouteId } from "../router.js";
import { CheckerPage } from "./CheckerPage.js";
import { DownloadsPage } from "./DownloadsPage.js";
import { HomePage } from "./HomePage.js";
import { PrivacyPage, TermsPage } from "./LegalPages.js";
import { PlaygroundPage } from "./PlaygroundPage.js";
import { PricingPage } from "./PricingPage.js";
import { TcoPage } from "./TcoPage.js";
import type { PortalPageProps } from "./types.js";

/**
 * Central page registration map for every portal route.
 */
export const DEFAULT_PORTAL_PAGES: Readonly<Record<PortalRouteId, ComponentType<PortalPageProps>>> =
  {
    home: HomePage,
    checker: CheckerPage,
    playground: PlaygroundPage,
    tco: TcoPage,
    pricing: PricingPage,
    downloads: DownloadsPage,
    privacy: PrivacyPage,
    terms: TermsPage,
  };

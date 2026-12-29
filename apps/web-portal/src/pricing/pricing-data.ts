import { trimEndChars } from "@zetik/ui";

export type CommercialPricingTier = "pro" | "enterprise";

export interface PricingMatrixRow {
  id: string;
  capabilityEn: string;
  capabilityFr: string;
  communityEn: string;
  communityFr: string;
  proEn: string;
  proFr: string;
  enterpriseEn: string;
  enterpriseFr: string;
}

/**
 * Builds the commercial B2B/Partner Portal subscription URL when `VITE_PORTAL_URL`
 * is configured, or returns `null` when unset (Phase 0 static portal mode).
 */
export function buildCommercialPortalUrl(
  portalUrl: string | undefined,
  tier: CommercialPricingTier,
): string | null {
  const trimmed = (portalUrl ?? "").trim();
  if (!trimmed) {
    return null;
  }
  const base = trimEndChars(trimmed, "/");
  return `${base}/subscribe?tier=${tier}`;
}

/** Authoritative PRD 07 Section 2 edition comparison matrix (12 capabilities). */
export const PRICING_MATRIX_ROWS: readonly PricingMatrixRow[] = [
  {
    id: "printers-users",
    capabilityEn: "Printers & Users",
    capabilityFr: "Imprimantes & utilisateurs",
    communityEn: "Unlimited (1 server)",
    communityFr: "Illimité (1 serveur)",
    proEn: "Unlimited (1 industrial site)",
    proFr: "Illimité (1 site industriel)",
    enterpriseEn: "Unlimited (Centralized multi-site)",
    enterpriseFr: "Illimité (Multi-usines centralisé)",
  },
  {
    id: "studio-offline",
    capabilityEn: "Zetik Studio Web & Offline Render",
    capabilityFr: "Zetik Studio Web & Rendu hors-ligne",
    communityEn: "Included",
    communityFr: "Inclus",
    proEn: "Included + Master Fragments",
    proFr: "Inclus + Fragments maîtres",
    enterpriseEn: "Included + Quality Diff Comparator",
    enterpriseFr: "Inclus + Comparateur Diff Qualité",
  },
  {
    id: "native-languages",
    capabilityEn: "Native Printer Languages (ZPL, TSPL, SBPL, DPL, PDF)",
    capabilityFr: "Langages natifs (ZPL, TSPL, SBPL, DPL, PDF)",
    communityEn: "Included",
    communityFr: "Inclus",
    proEn: "Included",
    proFr: "Inclus",
    enterpriseEn: "Included + CIJ/Laser line coders & UHF RFID",
    enterpriseFr: "Inclus + Codeurs ligne CIJ/Laser & RFID UHF",
  },
  {
    id: "normative-engine",
    capabilityEn: "Normative Engine (GS1 Sunrise 2027 & EU INCO)",
    capabilityFr: "Moteur normatif (GS1 Sunrise 2027 & INCO)",
    communityEn: "Included",
    communityFr: "Inclus",
    proEn: "Included",
    proFr: "Inclus",
    enterpriseEn: "Included + EU Battery DPP & GHS/CLP",
    enterpriseFr: "Inclus + Passeport Produit DPP & SGH/GHS",
  },
  {
    id: "api-erp",
    capabilityEn: "REST API & ERP Connectors",
    capabilityFr: "API REST & Connecteurs ERP",
    communityEn: "Included + Open-Source Odoo, ERPNext, Dolibarr",
    communityFr: "Inclus + Odoo, ERPNext, Dolibarr open source",
    proEn: "Included + Idempotency & Webhooks",
    proFr: "Inclus + Idempotence & Webhooks",
    enterpriseEn: "Included + SAP BC-XOM/IDoc, Dynamics, Sage X3",
    enterpriseFr: "Inclus + SAP BC-XOM/IDoc, Dynamics, Sage X3",
  },
  {
    id: "watched-folders-ot",
    capabilityEn: "Watched Folders (CSV/XML) & Industrial OT",
    capabilityFr: "Dossiers surveillés (CSV/XML) & OT industriel",
    communityEn: "—",
    communityFr: "—",
    proEn: "Included (Watched Folders + MQTT)",
    proFr: "Inclus (Dossiers surveillés + MQTT)",
    enterpriseEn: "Included + OPC-UA & Modbus TCP PLCs",
    enterpriseFr: "Inclus + Automates OPC-UA & Modbus TCP",
  },
  {
    id: "station-vision",
    capabilityEn: "Zetik Station (Shop-Floor Touch UI & Scales)",
    capabilityFr: "Zetik Station (Atelier tactile & Balances)",
    communityEn: "Single station",
    communityFr: "Poste simple",
    proEn: "Included (Multi-station + SICS/OHAUS scales)",
    proFr: "Inclus (Multi-postes + Balances SICS/OHAUS)",
    enterpriseEn: "Included + Inline ISO Vision Cameras",
    enterpriseFr: "Inclus + Caméras Vision ISO en ligne",
  },
  {
    id: "fleet-ha",
    capabilityEn: "Fleet Supervision, Head Odometer & Failover",
    capabilityFr: "Supervision flotte, Odomètre têtes & Bascule",
    communityEn: "Basic status",
    communityFr: "État basique",
    proEn: "Included (Pools & Auto-failover)",
    proFr: "Inclus (Pools & Failover auto)",
    enterpriseEn: "Included + HA Cluster (< 500 ms)",
    enterpriseFr: "Inclus + Cluster Haute Disponibilité (< 500 ms)",
  },
  {
    id: "topology",
    capabilityEn: "Central HQ + Disconnected Plants Topology",
    capabilityFr: "Topologie Siège central + Usines déconnectées",
    communityEn: "Single-server",
    communityFr: "Mono-serveur",
    proEn: "Single-site",
    proFr: "Mono-site",
    enterpriseEn: "Included (zetik-hub + autonomous zetik-edge)",
    enterpriseFr: "Inclus (zetik-hub + nœuds zetik-edge autonomes)",
  },
  {
    id: "part11-sso",
    capabilityEn: "Four-Eyes Quality Workflow, 21 CFR Part 11 & SSO",
    capabilityFr: "Workflow Qualité 4 yeux, 21 CFR Part 11 & SSO",
    communityEn: "—",
    communityFr: "—",
    proEn: "1-year audit ledger",
    proFr: "Journal d'audit 1 an",
    enterpriseEn: "Included (PQC Signatures + 10–30 yr Audit + SSO)",
    enterpriseFr: "Inclus (Signatures PQC + Audit 10–30 ans + SSO)",
  },
  {
    id: "migrate",
    capabilityEn: "Zetik Migrate (BarTender / NiceLabel Migration)",
    capabilityFr: "Zetik Migrate (Reprise BarTender / NiceLabel)",
    communityEn: "Single import",
    communityFr: "Import unitaire",
    proEn: "Batch import",
    proFr: "Import par lot",
    enterpriseEn: "Included + Certified Shadow Mode qualification",
    enterpriseFr: "Inclus + Homologation Shadow Mode certifiée",
  },
  {
    id: "support",
    capabilityEn: "Vendor Support & zetik-assist",
    capabilityFr: "Support Éditeur & zetik-assist",
    communityEn: "GitHub Community",
    communityFr: "Communauté GitHub",
    proEn: "Business-Hours SLA + Appliance",
    proFr: "Support SLA Jours Ouvrés + Appliance",
    enterpriseEn: "24/7 Critical Support (option) + Air-Gap .zdiag",
    enterpriseFr: "Support Critique 24/7 (option) + Air-Gap .zdiag",
  },
];

export const PRICING_DICTIONARY = {
  en: {
    eyebrow: "Transparent Public Pricing — Zero Per-Printer Tax",
    title: "Flat Per-Site Industrial Pricing with Unlimited Printers & Users",
    subtitle:
      "Every Zetik edition includes unlimited thermal printers and unlimited shop-floor operators. No per-printer surcharges, no Windows Server or SQL CALs, and no opaque quotes on standard tiers.",
    pillarUnlimited: "Unlimited Printers & Users",
    pillarLinux: "100% Linux Sovereignty",
    pillarZeroStop: "Zero Factory Stoppage",
    tierCommunityName: "Zetik Community",
    tierCommunityBadge: "AGPL-3.0-only",
    tierCommunityPrice: "€0",
    tierCommunityPeriod: "Forever · Self-hosted",
    tierCommunityDesc:
      "Complete deterministic thermal engine, Zetik Studio Web, GS1 Sunrise 2027 & INCO validator, REST API, and single-server spooler.",
    tierCommunityCta: "Download Zetik Community",
    tierProName: "Zetik Pro / Plant",
    tierProBadge: "Most Popular for SMEs",
    tierProPrice: "€190 HT",
    tierProPeriod: "/ month / industrial site",
    tierProDesc:
      "Supported Zetik OS Linux Appliance, 1-click signed atomic updates, Watched Folders, MQTT, printer pool auto-failover, and business-hours SLA.",
    tierProCtaPortal: "Subscribe via B2B Portal",
    tierEnterpriseName: "Zetik Enterprise",
    tierEnterpriseBadge: "Multi-Site & 21 CFR Part 11",
    tierEnterprisePrice: "€490–890 HT",
    tierEnterprisePeriod: "/ month / site (€590 standard)",
    tierEnterpriseDesc:
      "Central zetik-hub + offline-autonomous zetik-edge fleet, <500 ms HA cluster, Four-Eyes PQC approvals (Ed25519 + ML-DSA-65), SAP/OPC-UA/Vision.",
    tierEnterpriseCtaPortal: "Configure Enterprise in B2B Portal",
    phase0NoticeTitle: "Commercial Self-Service Billing Opening Soon",
    phase0NoticeBody:
      "Online self-service subscription checkout for Pro and Enterprise licenses is being finalized. Deploy Zetik Community immediately from the Air-Gap Download Center, build your 36-month business case in the TCO/ROI Simulator, or reach our commercial engineering team at sales@zetik.io.",
    phase0LinkDownloads: "Open Download Center",
    phase0LinkTco: "Run 36-Month TCO Simulator",
    matrixTitle: "Detailed Edition Comparison Matrix (PRD 07)",
    colCapability: "Product Capability",
    colCommunity: "Community (€0)",
    colPro: "Pro (€190/mo/site)",
    colEnterprise: "Enterprise (€490–890/mo/site)",
    annualDiscountNote: "Optional 15% discount on annual upfront billing for Pro and Enterprise.",
    tierCommunityHighlights:
      "Unlimited printers & users|Offline Zetik Studio Web|ZPL II, TSPL2, SBPL, DPL & PDF|Native GS1 Sunrise 2027 & INCO|REST API & Odoo/ERPNext addons",
    tierProHighlights:
      "Everything in Community + Master Fragments|Supported Zetik OS Appliance & A/B updates|Watched Folders (CSV/XML) & MQTT|Multi-station Zetik Station & SICS scales|Auto-failover & printhead odometer|Business-hours SLA (zetik-assist)",
    tierEnterpriseHighlights:
      "Everything in Pro + Hub & Edge air-gapped fleet|HA cluster failover (< 500 ms)|Four-Eyes & 21 CFR Part 11 PQC approvals|SAP, Sage X3, OPC-UA, RFID & Vision|24/7 critical option & air-gap .zdiag",
    bottomTcoTitle: "Estimate your 3-year savings",
    bottomTcoBody: "Compare flat per-site pricing against legacy per-printer licenses and Windows/SQL servers.",
    bottomTcoCta: "Open TCO Calculator",
    bottomDownloadsTitle: "Deploy Community in 5 minutes",
    bottomDownloadsBody: "Download signed {version} appliances, static musl binaries, and open-source ERP addons with zero signup.",
    bottomDownloadsCta: "Open Download Center",
  },
  fr: {
    eyebrow: "Grille tarifaire publique transparente — Zéro taxe par imprimante",
    title: "Tarification forfaitaire par site avec imprimantes et utilisateurs illimités",
    subtitle:
      "Chaque édition Zetik inclut un nombre illimité d'imprimantes thermiques et d'opérateurs atelier. Aucun surcoût par imprimante, aucune licence Windows Server / SQL et aucun mur « Nous contacter » sur les paliers standards.",
    pillarUnlimited: "Imprimantes & utilisateurs illimités",
    pillarLinux: "Souveraineté Linux 100 %",
    pillarZeroStop: "Zéro Arrêt Usine",
    tierCommunityName: "Zetik Community",
    tierCommunityBadge: "AGPL-3.0-only",
    tierCommunityPrice: "0 €",
    tierCommunityPeriod: "À vie · Auto-hébergé",
    tierCommunityDesc:
      "Moteur thermique déterministe complet, Zetik Studio Web, validateur GS1 Sunrise 2027 & INCO, API REST et spooler mono-serveur.",
    tierCommunityCta: "Télécharger Zetik Community",
    tierProName: "Zetik Pro / Usine",
    tierProBadge: "Recommandé PME",
    tierProPrice: "190 € HT",
    tierProPeriod: "/ mois / site industriel",
    tierProDesc:
      "Appliance Linux Zetik OS supportée, mises à jour atomiques signées en 1 clic, dossiers surveillés, MQTT, bascule automatique de pools et SLA jours ouvrés.",
    tierProCtaPortal: "Souscrire sur le Portail B2B",
    tierEnterpriseName: "Zetik Enterprise",
    tierEnterpriseBadge: "Multi-Sites & 21 CFR Part 11",
    tierEnterprisePrice: "490–890 € HT",
    tierEnterprisePeriod: "/ mois / site (590 € standard)",
    tierEnterpriseDesc:
      "Hub central zetik-hub + nœuds zetik-edge autonomes hors-ligne, cluster HA <500 ms, validation 4 yeux PQC (Ed25519 + ML-DSA-65), SAP/OPC-UA/Vision.",
    tierEnterpriseCtaPortal: "Configurer Enterprise sur le Portail B2B",
    phase0NoticeTitle: "Portail commercial libre-service bientôt disponible",
    phase0NoticeBody:
      "La souscription en ligne libre-service pour les licences Pro et Enterprise est en cours de finalisation. Déployez Zetik Community immédiatement depuis le Centre de Téléchargement, chiffrez votre ROI sur 36 mois dans le Simulateur TCO ou contactez notre équipe commerciale : sales@zetik.io.",
    phase0LinkDownloads: "Ouvrir les Téléchargements",
    phase0LinkTco: "Lancer le Simulateur TCO 36 mois",
    matrixTitle: "Matrice détaillée des éditions Zetik (PRD 07)",
    colCapability: "Capacité Produit",
    colCommunity: "Community (0 €)",
    colPro: "Pro (190 €/mois/site)",
    colEnterprise: "Enterprise (490–890 €/mois/site)",
    annualDiscountNote: "Remise optionnelle de 15 % sur la facturation annuelle pour Pro et Enterprise.",
    tierCommunityHighlights:
      "Imprimantes & utilisateurs illimités|Zetik Studio Web hors-ligne|ZPL II, TSPL2, SBPL, DPL & PDF|GS1 Sunrise 2027 & INCO natifs|API REST & addons Odoo/ERPNext",
    tierProHighlights:
      "Tout Community + Fragments maîtres|Appliance Zetik OS & mises à jour A/B|Dossiers surveillés (CSV/XML) & MQTT|Zetik Station multi-postes & Balances SICS|Failover auto & odomètre têtes|SLA jours ouvrés (zetik-assist)",
    tierEnterpriseHighlights:
      "Tout Pro + Hub & Edge air-gapped|Cluster HA haute disponibilité (< 500 ms)|Validation 4 yeux & 21 CFR Part 11 PQC|SAP, Sage X3, OPC-UA, RFID & Vision|Support critique 24/7 & .zdiag air-gap",
    bottomTcoTitle: "Estimez vos économies sur 3 ans",
    bottomTcoBody: "Comparez le forfait par site aux licences par imprimante et serveurs Windows/SQL.",
    bottomTcoCta: "Ouvrir le calculateur TCO",
    bottomDownloadsTitle: "Déployez Community en 5 minutes",
    bottomDownloadsBody: "Téléchargez les appliances signées {version}, binaires musl statiques et addons ERP open source sans inscription.",
    bottomDownloadsCta: "Ouvrir les Téléchargements",
  },
} as const;

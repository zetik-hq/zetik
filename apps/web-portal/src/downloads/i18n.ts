export const DOWNLOADS_DICTIONARY = {
  en: {
    eyebrow: "Air-Gap Download Center — Static Release Manifest",
    title: "Open Downloads, SHA-512 Verification & NIS2 / ANSSI PQC Compliance",
    subtitle:
      "Unrestricted, zero-registration access to Zetik OS Appliance images, static zetik-edge Linux binaries, and open-source External ERP Addons. Populated strictly from the versioned repository manifest with zero runtime external fetches.",
    releaseMeta: "Release v{version} · Manifest {manifestVersion} · {date}",
    coldRootTitle: "Public Zetik Cold Root Verification Fingerprint",
    coldRootSuiteLabel: "Cryptographic Suite",
    coldRootKeyIdLabel: "Key Identifier",
    coldRootFingerprintLabel: "SHA-512 Public Key Fingerprint",
    copyFingerprint: "Copy Cold Root Fingerprint",
    copied: "Copied!",
    verifyHint:
      "Verify offline after transfer to your air-gapped VLAN using sha512sum and zetik-os verify:",
    catApplianceTitle: "1. Zetik OS Appliance Images (.ova, .qcow2, .vhdx, .img.zst — x86_64 & ARM64)",
    catApplianceDesc:
      "Pre-hardened, read-only SquashFS Linux appliances with A/B atomic updates and signed CycloneDX SBOM.",
    catEdgeTitle: "2. zetik-edge Static Linux Binaries (x86_64 & ARM64 musl)",
    catEdgeDesc:
      "Single ~25 MiB zero-dependency static Rust musl daemon embedding REST API, thermal spooler, and local UI.",
    catErpTitle:
      "3. Open-Source External ERP Addons (Odoo: LGPL-3, ERPNext and Dolibarr: GPL-3.0-or-later)",
    catErpDesc:
      "Native Odoo, ERPNext, and Dolibarr connectors with idempotent print dispatch and audit logging.",
    catPkgRepoTitle: "4. Native Linux Packages (Signed Community apt & dnf Repository)",
    catPkgRepoDesc:
      "Install and update zetik-edge (and zetik-relay) via native Debian/Ubuntu or RHEL/Rocky/AlmaLinux package managers with GPG-verified repository metadata.",
    pkgRepoUrlLabel: "Repository Base URL",
    pkgRepoGpgKeyLabel: "GPG Public Key",
    pkgRepoCopyApt: "Copy apt commands",
    pkgRepoCopyDnf: "Copy dnf commands",
    pkgRepoStaticHint:
      "Commands are displayed as static text with zero external requests on page load. Run them from a connected staging host or mirror into your air-gapped repository.",
    colArtifact: "Artifact",
    colPlatform: "Format / Arch",
    colLicense: "License / Size",
    colChecksum: "SHA-512 Checksum",
    copySha512: "Copy SHA-512",
    downloadPathLabel: "Artifact path",
    catDocsTitle: "5. Offline Documentation Archive (EN / FR + Pagefind)",
    catDocsDesc:
      "Self-contained static documentation archive with English and French pages, offline Pagefind search index, and local fonts for air-gapped networks.",
    nis2Title: "{num}. NIS2 & ANSSI Post-Quantum Compliance Matrix",
    nis2Desc:
      "Security Architecture Dossier (PAS) mapping regulatory requirements to native Zetik capabilities and verifiable CISO proofs.",
    colRequirement: "NIS2 / ANSSI Requirement",
    colResponse: "Native Zetik Architecture",
    colProof: "Verifiable CISO Proof",
    chipDisk: "Disk < 2 GB",
    chipRam: "RAM 512 MB",
    downloadAction: "Download {format}",
    filterAll: "All",
    edgeFilterLabel: "Filter Linux binaries by architecture",
    pkgFilterLabel: "Filter package manager commands",
  },
  fr: {
    eyebrow: "Centre de téléchargement Air-Gap — Manifeste statique versionné",
    title: "Téléchargements ouverts, empreintes SHA-512 & Matrice NIS2 / ANSSI PQC",
    subtitle:
      "Accès libre sans inscription aux images Zetik OS Appliance, binaires Linux statiques zetik-edge et addons ERP open source. Alimenté exclusivement par le manifeste statique du dépôt sans aucun appel réseau externe.",
    releaseMeta: "Version v{version} · Manifeste {manifestVersion} · {date}",
    coldRootTitle: "Empreinte publique racine froide Zetik (Cold Root)",
    coldRootSuiteLabel: "Suite cryptographique",
    coldRootKeyIdLabel: "Identifiant de clé",
    coldRootFingerprintLabel: "Empreinte SHA-512 de la clé publique",
    copyFingerprint: "Copier l'empreinte Cold Root",
    copied: "Copié !",
    verifyHint:
      "Vérifiez hors-ligne après transfert sur votre VLAN air-gap avec sha512sum et zetik-os verify :",
    catApplianceTitle: "1. Images Zetik OS Appliance (.ova, .qcow2, .vhdx, .img.zst — x86_64 & ARM64)",
    catApplianceDesc:
      "Appliances Linux durcies en SquashFS lecture seule avec mises à jour atomiques A/B et SBOM CycloneDX signé.",
    catEdgeTitle: "2. Binaires Linux statiques zetik-edge (x86_64 & ARM64 musl)",
    catEdgeDesc:
      "Démon Rust musl statique unique (~25 Mio) sans dépendance embarquant API REST, spooler thermique et interface locale.",
    catErpTitle:
      "3. Addons ERP externes Open Source (Odoo : LGPL-3, ERPNext et Dolibarr : GPL-3.0-or-later)",
    catErpDesc:
      "Connecteurs natifs Odoo, ERPNext et Dolibarr avec envoi idempotent et journalisation d'audit.",
    catPkgRepoTitle: "4. Paquets Linux natifs (Dépôt Community signé apt & dnf)",
    catPkgRepoDesc:
      "Installez et mettez à jour zetik-edge (et zetik-relay) via les gestionnaires de paquets natifs Debian/Ubuntu ou RHEL/Rocky/AlmaLinux avec métadonnées vérifiées par GPG.",
    pkgRepoUrlLabel: "URL de base du dépôt",
    pkgRepoGpgKeyLabel: "Clé publique GPG",
    pkgRepoCopyApt: "Copier les commandes apt",
    pkgRepoCopyDnf: "Copier les commandes dnf",
    pkgRepoStaticHint:
      "Les commandes sont affichées en texte statique sans aucune requête externe au chargement. Exécutez-les depuis un hôte connecté ou synchronisez-les vers votre dépôt air-gap.",
    colArtifact: "Artefact",
    colPlatform: "Format / Arch",
    colLicense: "Licence / Taille",
    colChecksum: "Empreinte SHA-512",
    copySha512: "Copier SHA-512",
    downloadPathLabel: "Chemin artefact",
    catDocsTitle: "5. Archive de documentation hors-ligne (EN / FR + Pagefind)",
    catDocsDesc:
      "Archive statique autonome incluant les pages anglaises et françaises, l'index de recherche Pagefind hors-ligne et les polices locales pour réseaux air-gap.",
    nis2Title: "{num}. Matrice de conformité NIS2 & ANSSI Post-Quantique",
    nis2Desc:
      "Dossier d'architecture sécurité (PAS) associant chaque exigence réglementaire à la réponse native Zetik et à sa preuve vérifiable RSSI.",
    colRequirement: "Exigence NIS2 / ANSSI",
    colResponse: "Réponse native Zetik",
    colProof: "Preuve vérifiable pour le RSSI",
    chipDisk: "Disque < 2 Go",
    chipRam: "RAM 512 Mo",
    downloadAction: "Télécharger {format}",
    filterAll: "Tous",
    edgeFilterLabel: "Filtrer les binaires Linux par architecture",
    pkgFilterLabel: "Filtrer les commandes de gestionnaire de paquets",
  },
} as const;

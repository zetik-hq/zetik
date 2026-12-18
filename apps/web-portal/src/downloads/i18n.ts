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
    catApplianceTitle: "1. Zetik OS Appliance Images (.ova, .qcow2, .img.zst — x86_64 & ARM64)",
    catApplianceDesc:
      "Pre-hardened, read-only SquashFS Linux appliances with A/B atomic updates and signed CycloneDX SBOM.",
    catEdgeTitle: "2. zetik-edge Static Linux Binaries (x86_64 & ARM64 musl)",
    catEdgeDesc:
      "Single ~25 MiB zero-dependency static Rust musl daemon embedding REST API, thermal spooler, and local UI.",
    catErpTitle: "3. Open-Source External ERP Addons (GPL-3.0-or-later)",
    catErpDesc:
      "Native connectors for Odoo, ERPNext, and Dolibarr with idempotent print dispatch and audit logging.",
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
    nis2Title: "5. NIS2 & ANSSI Post-Quantum Compliance Matrix",
    nis2Desc:
      "Security Architecture Dossier (PAS) mapping regulatory requirements to native Zetik capabilities and verifiable CISO proofs.",
    colRequirement: "NIS2 / ANSSI Requirement",
    colResponse: "Native Zetik Architecture",
    colProof: "Verifiable CISO Proof",
  },
  fr: {
    eyebrow: "Centre de telechargement Air-Gap — Manifeste statique versionne",
    title: "Telechargements ouverts, empreintes SHA-512 & Matrice NIS2 / ANSSI PQC",
    subtitle:
      "Acces libre sans inscription aux images Zetik OS Appliance, binaires Linux statiques zetik-edge et addons ERP open source. Alimente exclusivement par le manifeste statique du depot sans aucun appel reseau externe.",
    releaseMeta: "Version v{version} · Manifeste {manifestVersion} · {date}",
    coldRootTitle: "Empreinte publique racine froide Zetik (Cold Root)",
    coldRootSuiteLabel: "Suite cryptographique",
    coldRootKeyIdLabel: "Identifiant de cle",
    coldRootFingerprintLabel: "Empreinte SHA-512 de la cle publique",
    copyFingerprint: "Copier l'empreinte Cold Root",
    copied: "Copie !",
    verifyHint:
      "Verifiez hors-ligne apres transfert sur votre VLAN air-gap avec sha512sum et zetik-os verify :",
    catApplianceTitle: "1. Images Zetik OS Appliance (.ova, .qcow2, .img.zst — x86_64 & ARM64)",
    catApplianceDesc:
      "Appliances Linux durcies en SquashFS lecture seule avec mises a jour atomiques A/B et SBOM CycloneDX signe.",
    catEdgeTitle: "2. Binaires Linux statiques zetik-edge (x86_64 & ARM64 musl)",
    catEdgeDesc:
      "Demon Rust musl statique unique (~25 Mio) sans dependance embarquant API REST, spooler thermique et interface locale.",
    catErpTitle: "3. Addons ERP externes Open Source (GPL-3.0-or-later)",
    catErpDesc:
      "Connecteurs natifs pour Odoo, ERPNext et Dolibarr avec envoi idempotent et journalisation d'audit.",
    catPkgRepoTitle: "4. Paquets Linux natifs (Depot Community signe apt & dnf)",
    catPkgRepoDesc:
      "Installez et mettez a jour zetik-edge (et zetik-relay) via les gestionnaires de paquets natifs Debian/Ubuntu ou RHEL/Rocky/AlmaLinux avec metadonnees verifiees par GPG.",
    pkgRepoUrlLabel: "URL de base du depot",
    pkgRepoGpgKeyLabel: "Cle publique GPG",
    pkgRepoCopyApt: "Copier les commandes apt",
    pkgRepoCopyDnf: "Copier les commandes dnf",
    pkgRepoStaticHint:
      "Les commandes sont affichees en texte statique sans aucune requete externe au chargement. Executez-les depuis un hote connecte ou synchronisez-les vers votre depot air-gap.",
    colArtifact: "Artefact",
    colPlatform: "Format / Arch",
    colLicense: "Licence / Taille",
    colChecksum: "Empreinte SHA-512",
    copySha512: "Copier SHA-512",
    downloadPathLabel: "Chemin artefact",
    nis2Title: "5. Matrice de conformite NIS2 & ANSSI Post-Quantique",
    nis2Desc:
      "Dossier d'architecture securite (PAS) associant chaque exigence reglementaire a la reponse native Zetik et a sa preuve verifiable RSSI.",
    colRequirement: "Exigence NIS2 / ANSSI",
    colResponse: "Reponse native Zetik",
    colProof: "Preuve verifiable pour le RSSI",
  },
} as const;

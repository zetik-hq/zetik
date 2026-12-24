/** Privacy policy and terms of service, shared by the React pages and the prerendered HTML. */

export type LegalDocumentId = "privacy" | "terms";

export interface LegalSection {
  heading: string;
  paragraphs: readonly string[];
  items?: readonly string[];
}

export interface LegalDocument {
  eyebrow: string;
  title: string;
  subtitle: string;
  updated: string;
  sections: readonly LegalSection[];
}

const PRIVACY_EN: LegalDocument = {
  eyebrow: "Legal",
  title: "Privacy policy",
  subtitle:
    "What data zetik.io, docs.zetik.io and the Zetik Print connectors for ERP systems handle, and who receives it.",
  updated: "Last updated: December 24, 2026",
  sections: [
    {
      heading: "Who this policy covers",
      paragraphs: [
        "This policy covers the zetik.io website, the docs.zetik.io documentation and the Zetik Print connectors for Odoo, ERPNext and Dolibarr. Mathieu Piton, a sole proprietor (entrepreneur individuel, EI), publishes them under the Zetik name. Postal address: 2 impasse du Printemps, 17130 Montendre, France. Phone: +33 5 86 91 00 22. French business registration number (SIREN): 835 134 487. Publication director: Mathieu Piton. For any privacy question, write to privacy@zetik.io.",
        "Software that you install on your own servers runs under your control. You decide which data it processes and how long it is kept.",
      ],
    },
    {
      heading: "What the website stores in your browser",
      paragraphs: [
        "The website sets no cookies and has no advertising trackers. It keeps two settings in your browser's local storage: the display theme and the language. They are not sent to us, and you can delete them from your browser settings.",
      ],
    },
    {
      heading: "Labels and files you open in the online tools",
      paragraphs: [
        "The barcode checker, the ZPL playground and the label preview run inside your browser. The labels, images and values you enter there are not uploaded to us.",
      ],
    },
    {
      heading: "Hosting",
      paragraphs: [
        "Cloudflare, Inc., 101 Townsend St, San Francisco, CA 94107, USA, phone +1 (650) 319-8930, hosts the website and the documentation. To deliver a page, Cloudflare processes technical data such as your IP address, your browser type and the address of the page. It also asks browsers to report network errors when they fail to reach the site. Cloudflare is based in the United States and may process this data outside the European Union.",
        "We rely on our legitimate interest in running a secure and available website.",
      ],
    },
    {
      heading: "Audience measurement",
      paragraphs: [
        "We use Cloudflare Web Analytics to count page views and measure page load times. It sets no cookies, stores nothing in your browser and does not follow you from one site to another. Cloudflare receives your IP address with the request and does not keep it.",
        "The measurement script is not loaded for visitors located in the European Economic Area, the United Kingdom or Switzerland. We rely on our legitimate interest in knowing how the website is used and how fast it loads.",
      ],
    },
    {
      heading: "When you write to us",
      paragraphs: [
        "If you send us an email, we receive your address and what you write. We use them to answer you and to follow up on your request. We delete them three years after our last exchange, unless the law requires us to keep them longer.",
      ],
    },
    {
      heading: "The ERP connectors",
      paragraphs: [
        "When you print a label, the connector sends the following data from your ERP to the Zetik Edge node you paired with it:",
      ],
      items: [
        "the printer pool and the label template",
        "the values of the fields you mapped to the label",
        "the output options, such as the number of copies",
      ],
    },
    {
      heading: "Where connector data goes",
      paragraphs: [
        "Mapped fields can contain personal data, for example a customer name on a shipping label. The connector sends them to your node, not to a Zetik server. The node returns the job status to your ERP. If you use relay mode, the traffic passes through the relay you configured.",
        "You choose the mapped fields, so you are responsible for the personal data they contain.",
      ],
    },
    {
      heading: "Your rights",
      paragraphs: [
        "You can ask us for access to your personal data, or ask us to correct it, delete it or restrict its use. You can also object to its use. Write to privacy@zetik.io. If our answer does not satisfy you, you can complain to the data protection authority of your country.",
      ],
    },
    {
      heading: "Changes",
      paragraphs: [
        "When this policy changes, we publish the new version on this page and update the date at the top.",
      ],
    },
  ],
};

const PRIVACY_FR: LegalDocument = {
  eyebrow: "Informations juridiques",
  title: "Politique de confidentialité",
  subtitle:
    "Les données que traitent zetik.io, docs.zetik.io et les connecteurs Zetik Print pour ERP, et leurs destinataires.",
  updated: "Dernière mise à jour : 24 décembre 2026",
  sections: [
    {
      heading: "Ce que couvre cette politique",
      paragraphs: [
        "Cette politique couvre le site zetik.io, la documentation docs.zetik.io et les connecteurs Zetik Print pour Odoo, ERPNext et Dolibarr. Mathieu Piton, entrepreneur individuel (EI), les édite sous le nom Zetik. Adresse postale : 2 impasse du Printemps, 17130 Montendre, France. Téléphone : 05 86 91 00 22. SIREN : 835 134 487. Directeur de la publication : Mathieu Piton. Pour toute question sur vos données, écrivez à privacy@zetik.io.",
        "Les logiciels que vous installez sur vos propres serveurs restent sous votre contrôle. Vous décidez des données qu'ils traitent et de leur durée de conservation.",
      ],
    },
    {
      heading: "Ce que le site enregistre dans votre navigateur",
      paragraphs: [
        "Le site ne dépose aucun cookie et n'utilise aucun traceur publicitaire. Il garde deux réglages dans le stockage local de votre navigateur : le thème d'affichage et la langue. Ils ne nous sont pas envoyés et vous pouvez les supprimer depuis les réglages du navigateur.",
      ],
    },
    {
      heading: "Étiquettes et fichiers ouverts dans les outils en ligne",
      paragraphs: [
        "Le vérificateur de codes-barres, le playground ZPL et l'aperçu d'étiquette fonctionnent dans votre navigateur. Les étiquettes, les images et les valeurs que vous y saisissez ne nous sont pas transmises.",
      ],
    },
    {
      heading: "Hébergement",
      paragraphs: [
        "Cloudflare, Inc., 101 Townsend St, San Francisco, CA 94107, États-Unis, téléphone +1 (650) 319-8930, héberge le site et la documentation. Pour afficher une page, Cloudflare traite des informations techniques comme votre adresse IP, le type de navigateur et l'adresse de la page. Il demande aussi aux navigateurs de signaler les erreurs réseau lorsqu'ils ne parviennent pas à joindre le site. Cloudflare est établi aux États-Unis et peut traiter ces informations hors de l'Union européenne.",
        "Ce traitement repose sur notre intérêt légitime à exploiter un site sûr et disponible.",
      ],
    },
    {
      heading: "Mesure d'audience",
      paragraphs: [
        "Nous utilisons Cloudflare Web Analytics pour compter les pages vues et mesurer leur temps de chargement. Cet outil ne dépose aucun cookie, n'enregistre rien dans votre navigateur et ne vous suit pas d'un site à l'autre. Cloudflare reçoit votre adresse IP avec la requête et ne la conserve pas.",
        "Le script de mesure n'est pas chargé pour les visiteurs situés dans l'Espace économique européen, au Royaume-Uni ou en Suisse. Ce traitement repose sur notre intérêt légitime à savoir comment le site est utilisé et à quelle vitesse il se charge.",
      ],
    },
    {
      heading: "Quand vous nous écrivez",
      paragraphs: [
        "Si vous nous envoyez un email, nous recevons votre adresse et le contenu du message. Nous nous en servons pour vous répondre et suivre votre demande. Nous les supprimons trois ans après notre dernier échange, sauf si la loi impose de les garder plus longtemps.",
      ],
    },
    {
      heading: "Les connecteurs ERP",
      paragraphs: [
        "Quand vous imprimez une étiquette, le connecteur envoie depuis votre ERP les informations suivantes au nœud Zetik Edge que vous lui avez associé :",
      ],
      items: [
        "le groupe d'imprimantes et le modèle d'étiquette",
        "les valeurs des champs que vous avez reliés à l'étiquette",
        "les options de sortie, comme le nombre d'exemplaires",
      ],
    },
    {
      heading: "Où vont les données des connecteurs",
      paragraphs: [
        "Les champs reliés peuvent contenir des données personnelles, par exemple le nom d'un client sur une étiquette d'expédition. Le connecteur les envoie à votre nœud, pas à un serveur de Zetik. Le nœud renvoie l'état de l'impression à votre ERP. En mode relais, les échanges passent par le relais que vous avez configuré.",
        "Vous choisissez les champs reliés : vous êtes donc responsable des données personnelles qu'ils contiennent.",
      ],
    },
    {
      heading: "Vos droits",
      paragraphs: [
        "Vous pouvez nous demander l'accès à vos données personnelles, leur rectification, leur effacement ou la limitation de leur usage. Vous pouvez aussi vous opposer à leur traitement. Écrivez à privacy@zetik.io. Si notre réponse ne vous satisfait pas, vous pouvez saisir l'autorité de protection des données de votre pays.",
      ],
    },
    {
      heading: "Modifications",
      paragraphs: [
        "Quand cette politique change, nous publions la nouvelle version sur cette page et mettons à jour la date indiquée en haut.",
      ],
    },
  ],
};

const TERMS_EN: LegalDocument = {
  eyebrow: "Legal",
  title: "Terms of service",
  subtitle:
    "The terms for using zetik.io, its online tools and the Zetik Print connectors for ERP systems.",
  updated: "Last updated: December 24, 2026",
  sections: [
    {
      heading: "What these terms cover",
      paragraphs: [
        "These terms apply to the zetik.io website, its online tools, the docs.zetik.io documentation and the Zetik Print connectors for Odoo, ERPNext and Dolibarr. Mathieu Piton, a sole proprietor (entrepreneur individuel, EI), publishes them under the Zetik name. Postal address: 2 impasse du Printemps, 17130 Montendre, France. Phone: +33 5 86 91 00 22. French business registration number (SIREN): 835 134 487. Publication director: Mathieu Piton. By using them, you accept these terms.",
        "The website and the documentation are hosted by Cloudflare, Inc., 101 Townsend St, San Francisco, CA 94107, USA, phone +1 (650) 319-8930.",
        "Zetik Pro and Enterprise are sold under a separate agreement. If that agreement and these terms differ, the agreement applies.",
      ],
    },
    {
      heading: "Software licenses",
      paragraphs: [
        "Each program is distributed under its own license. These terms do not reduce the rights that license gives you.",
      ],
      items: [
        "Zetik Community: AGPL-3.0-only",
        "Connector for Odoo: LGPL-3",
        "Connectors for ERPNext and Dolibarr: GPL-3.0-or-later",
      ],
    },
    {
      heading: "The ERP connectors",
      paragraphs: [
        "The connectors are free. They need a Zetik Edge node, which you install and run yourself. You are responsible for the node, the printers, the ERP and the pairing keys that link them.",
        "Test your templates and your field mapping before you print labels in production.",
      ],
    },
    {
      heading: "The online tools",
      paragraphs: [
        "The barcode checker, the ZPL playground and the cost calculator are free and need no account. Their results help you prepare a label or a budget. They are not a certification, a quote or a guarantee that a label meets a standard or a customer's requirements.",
      ],
    },
    {
      heading: "Acceptable use",
      paragraphs: [
        "Do not disrupt the website, try to get unauthorized access to it or use it to break the law. To report a vulnerability, write to security@zetik.io.",
      ],
    },
    {
      heading: "Names and trademarks",
      paragraphs: [
        "The software licenses give no right to use the Zetik name or logo to present your own product as ours. Odoo, ERPNext, Frappe, Dolibarr and the other product names on this website belong to their owners, who do not endorse Zetik.",
      ],
    },
    {
      heading: "Warranty and liability",
      paragraphs: [
        "The website, the online tools and the free software are provided as they are, without a commitment on availability or on fitness for a particular use. To the extent the law allows, Zetik is not liable for indirect losses such as lost production, lost data or rejected labels.",
        "Nothing in these terms limits a liability or a consumer right that the law does not allow us to limit.",
      ],
    },
    {
      heading: "Governing law",
      paragraphs: [
        "French law governs these terms. If you are a consumer, you keep the protection of the mandatory consumer rules of the country where you live.",
      ],
    },
    {
      heading: "Support and contact",
      paragraphs: [
        "For help with a connector, write to oss@zetik.io. For any other question, write to sales@zetik.io. Free software comes with no guaranteed response time.",
      ],
    },
    {
      heading: "Changes",
      paragraphs: [
        "When these terms change, we publish the new version on this page and update the date at the top. The new version applies from that date.",
      ],
    },
  ],
};

const TERMS_FR: LegalDocument = {
  eyebrow: "Informations juridiques",
  title: "Conditions d'utilisation",
  subtitle:
    "Les conditions d'utilisation de zetik.io, de ses outils en ligne et des connecteurs Zetik Print pour ERP.",
  updated: "Dernière mise à jour : 24 décembre 2026",
  sections: [
    {
      heading: "Ce que couvrent ces conditions",
      paragraphs: [
        "Ces conditions s'appliquent au site zetik.io, à ses outils en ligne, à la documentation docs.zetik.io et aux connecteurs Zetik Print pour Odoo, ERPNext et Dolibarr. Mathieu Piton, entrepreneur individuel (EI), les édite sous le nom Zetik. Adresse postale : 2 impasse du Printemps, 17130 Montendre, France. Téléphone : 05 86 91 00 22. SIREN : 835 134 487. Directeur de la publication : Mathieu Piton. En les utilisant, vous acceptez ces conditions.",
        "Le site et la documentation sont hébergés par Cloudflare, Inc., 101 Townsend St, San Francisco, CA 94107, États-Unis, téléphone +1 (650) 319-8930.",
        "Zetik Pro et Enterprise sont vendus dans le cadre d'un contrat distinct. Si ce contrat et ces conditions diffèrent, le contrat s'applique.",
      ],
    },
    {
      heading: "Licences des logiciels",
      paragraphs: [
        "Chaque logiciel est distribué sous sa propre licence. Ces conditions ne réduisent pas les droits que cette licence vous accorde.",
      ],
      items: [
        "Zetik Community : AGPL-3.0-only",
        "Connecteur pour Odoo : LGPL-3",
        "Connecteurs pour ERPNext et Dolibarr : GPL-3.0-or-later",
      ],
    },
    {
      heading: "Les connecteurs ERP",
      paragraphs: [
        "Les connecteurs sont gratuits. Ils ont besoin d'un nœud Zetik Edge, que vous installez et exploitez vous-même. Vous êtes responsable du nœud, des imprimantes, de l'ERP et des clés d'association qui les relient.",
        "Testez vos modèles et la correspondance des champs avant d'imprimer des étiquettes en production.",
      ],
    },
    {
      heading: "Les outils en ligne",
      paragraphs: [
        "Le vérificateur de codes-barres, le playground ZPL et le calculateur de budget sont gratuits et ne demandent pas de compte. Leurs résultats vous aident à préparer une étiquette ou un budget. Ils ne constituent ni une certification, ni un devis, ni la garantie qu'une étiquette respecte une norme ou les exigences d'un client.",
      ],
    },
    {
      heading: "Usage acceptable",
      paragraphs: [
        "Ne perturbez pas le site, ne tentez pas d'y accéder sans autorisation et ne l'utilisez pas pour enfreindre la loi. Pour signaler une vulnérabilité, écrivez à security@zetik.io.",
      ],
    },
    {
      heading: "Noms et marques",
      paragraphs: [
        "Les licences des logiciels ne donnent pas le droit d'utiliser le nom ou le logo Zetik pour présenter votre propre produit comme le nôtre. Odoo, ERPNext, Frappe, Dolibarr et les autres noms de produits cités sur ce site appartiennent à leurs propriétaires, qui ne cautionnent pas Zetik.",
      ],
    },
    {
      heading: "Garantie et responsabilité",
      paragraphs: [
        "Le site, les outils en ligne et les logiciels gratuits sont fournis en l'état, sans engagement de disponibilité ni d'adaptation à un usage particulier. Dans les limites permises par la loi, Zetik ne répond pas des dommages indirects comme une perte de production, une perte de fichiers ou un refus d'étiquettes.",
        "Rien dans ces conditions ne limite une responsabilité ou un droit du consommateur que la loi interdit de limiter.",
      ],
    },
    {
      heading: "Droit applicable",
      paragraphs: [
        "Ces conditions sont soumises au droit français. Si vous êtes un consommateur, vous gardez la protection des règles impératives de votre pays de résidence.",
      ],
    },
    {
      heading: "Assistance et contact",
      paragraphs: [
        "Pour obtenir de l'aide sur un connecteur, écrivez à oss@zetik.io. Pour toute autre question, écrivez à sales@zetik.io. Les logiciels gratuits n'ouvrent droit à aucun délai de réponse garanti.",
      ],
    },
    {
      heading: "Modifications",
      paragraphs: [
        "Quand ces conditions changent, nous publions la nouvelle version sur cette page et mettons à jour la date indiquée en haut. La nouvelle version s'applique à partir de cette date.",
      ],
    },
  ],
};

export const LEGAL_DOCUMENTS: Readonly<
  Record<LegalDocumentId, Readonly<Record<"en" | "fr", LegalDocument>>>
> = {
  privacy: { en: PRIVACY_EN, fr: PRIVACY_FR },
  terms: { en: TERMS_EN, fr: TERMS_FR },
};

function escapeHtml(text: string): string {
  return text.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;");
}

/** Full text of a legal document as static HTML, so it can be read without JavaScript. */
export function renderLegalBodyHtml(id: LegalDocumentId, locale: "en" | "fr"): string {
  const doc = LEGAL_DOCUMENTS[id][locale];
  const lines = [
    `<main data-prerendered="${locale}" data-route="${id}">`,
    `  <h1>${escapeHtml(doc.title)}</h1>`,
    `  <p>${escapeHtml(doc.subtitle)}</p>`,
    `  <p>${escapeHtml(doc.updated)}</p>`,
  ];
  for (const section of doc.sections) {
    lines.push(`  <h2>${escapeHtml(section.heading)}</h2>`);
    for (const paragraph of section.paragraphs) lines.push(`  <p>${escapeHtml(paragraph)}</p>`);
    if (section.items) {
      lines.push("  <ul>");
      for (const item of section.items) lines.push(`    <li>${escapeHtml(item)}</li>`);
      lines.push("  </ul>");
    }
  }
  lines.push("</main>");
  return lines.join("\n");
}

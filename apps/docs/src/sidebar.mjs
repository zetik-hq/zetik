/**
 * Task-ordered user-journey sidebar configuration for Zetik Docs.
 *
 * Lists the ten journey sections in go-live order for both EN and FR.
 * Synced migration reference docs (`migrate`) stay nested under
 * "Move from your old labels".
 */
export const sidebar = [
  {
    label: "Install",
    translations: { fr: "Installer" },
    items: [{ autogenerate: { directory: "install" } }],
  },
  {
    label: "Connect a printer",
    translations: { fr: "Connecter une imprimante" },
    items: [{ autogenerate: { directory: "connect-a-printer" } }],
  },
  {
    label: "Design a label",
    translations: { fr: "Concevoir une étiquette" },
    items: [{ autogenerate: { directory: "design-a-label" } }],
  },
  {
    label: "Print",
    translations: { fr: "Imprimer" },
    items: [{ autogenerate: { directory: "print" } }],
  },
  {
    label: "Supervise",
    translations: { fr: "Superviser" },
    items: [{ autogenerate: { directory: "supervise" } }],
  },
  {
    label: "Connect your ERP or machines",
    translations: { fr: "Connecter votre ERP ou vos machines" },
    items: [{ autogenerate: { directory: "connect-your-erp-or-machines" } }],
  },
  {
    label: "Move from your old labels",
    translations: { fr: "Migrer vos anciennes étiquettes" },
    items: [
      { autogenerate: { directory: "move-from-your-old-labels" } },
      {
        label: "Legacy Import Reference",
        translations: { fr: "Référence import legacy" },
        items: [{ autogenerate: { directory: "migrate" } }],
      },
    ],
  },
  {
    label: "Use cases",
    translations: { fr: "Cas d'usage" },
    items: [{ autogenerate: { directory: "use-cases" } }],
  },
  {
    label: "Reference",
    translations: { fr: "Référence" },
    items: [{ autogenerate: { directory: "reference" } }],
  },
  {
    label: "Contribute",
    translations: { fr: "Contribuer" },
    items: [{ autogenerate: { directory: "contribute" } }],
  },
];

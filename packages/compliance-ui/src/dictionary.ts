import type { TranslationDictionary } from "@zetik/ui";

type ComparatorKey =
  | "before"
  | "after"
  | "modeGroup"
  | "sideBySide"
  | "overlay"
  | "curtain"
  | "zoomIn"
  | "zoomOut"
  | "afterOpacity"
  | "curtainPosition"
  | "deltaTitle"
  | "identical"
  | "loading"
  | "error"
  | "changedDots"
  | "legendBlack"
  | "legendSpotRed"
  | "legendOutline"
  | "kind.added"
  | "kind.removed"
  | "kind.modified"
  | "kind.reordered"
  | "category.geometry"
  | "category.text"
  | "category.formula"
  | "category.allergen_emphasis"
  | "category.gs1_binding"
  | "category.barcode"
  | "category.rfid"
  | "category.translation"
  | "category.variable"
  | "category.master_fragment"
  | "category.canvas"
  | "category.document"
  | "category.layer_structure"
  | "category.style";

/** EN/FR strings for the Four-Eyes comparator. */
export const COMPARATOR_DICTIONARY: TranslationDictionary<ComparatorKey> = {
  en: {
    before: "Before",
    after: "After",
    modeGroup: "Comparison view",
    sideBySide: "Side by side",
    overlay: "Overlay",
    curtain: "Curtain",
    zoomIn: "Zoom in",
    zoomOut: "Zoom out",
    afterOpacity: "After opacity",
    curtainPosition: "Curtain position",
    deltaTitle: "Structural changes",
    identical: "No difference between the two revisions.",
    loading: "Rendering both revisions…",
    error: "Comparison failed: {reason}",
    changedDots: "{count} changed dots",
    legendBlack: "Black ink",
    legendSpotRed: "SpotRed #D62828",
    legendOutline: "Change",
    "kind.added": "added",
    "kind.removed": "removed",
    "kind.modified": "modified",
    "kind.reordered": "reordered",
    "category.geometry": "Geometry",
    "category.text": "Text",
    "category.formula": "Formula",
    "category.allergen_emphasis": "Allergen emphasis",
    "category.gs1_binding": "GS1 binding",
    "category.barcode": "Barcode",
    "category.rfid": "RFID",
    "category.translation": "Translation",
    "category.variable": "Variable",
    "category.master_fragment": "Master Fragment",
    "category.canvas": "Canvas",
    "category.document": "Document",
    "category.layer_structure": "Layer structure",
    "category.style": "Style",
  },
  fr: {
    before: "Avant",
    after: "Après",
    modeGroup: "Vue de comparaison",
    sideBySide: "Côte à côte",
    overlay: "Superposition",
    curtain: "Rideau",
    zoomIn: "Zoom avant",
    zoomOut: "Zoom arrière",
    afterOpacity: "Opacité après",
    curtainPosition: "Position du rideau",
    deltaTitle: "Changements structurels",
    identical: "Aucune différence entre les deux révisions.",
    loading: "Rendu des deux révisions…",
    error: "Échec de la comparaison : {reason}",
    changedDots: "{count} points modifiés",
    legendBlack: "Encre noire",
    legendSpotRed: "SpotRed #D62828",
    legendOutline: "Changement",
    "kind.added": "ajouté",
    "kind.removed": "supprimé",
    "kind.modified": "modifié",
    "kind.reordered": "réordonné",
    "category.geometry": "Géométrie",
    "category.text": "Texte",
    "category.formula": "Formule",
    "category.allergen_emphasis": "Mise en évidence allergènes",
    "category.gs1_binding": "Liaison GS1",
    "category.barcode": "Code-barres",
    "category.rfid": "RFID",
    "category.translation": "Traduction",
    "category.variable": "Variable",
    "category.master_fragment": "Master Fragment",
    "category.canvas": "Canevas",
    "category.document": "Document",
    "category.layer_structure": "Structure des calques",
    "category.style": "Style",
  },
};

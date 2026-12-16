/** Shared Four-Eyes compliance comparator for Studio and the Hub console. */
export {
  classifyStructuralDiff,
  highlightBoxesUm,
  layerBoundingBox,
  unionBoundingBox,
  type BoundingBoxUm,
  type ChangeCategory,
  type ChangeHighlight,
  type ComplianceChange,
} from "./classify.js";
export { boxUmToDots, classifyDot, diffFrames, type DotClass, type FrameDiff, type RgbaFrame } from "./frames.js";
export { COMPARATOR_DICTIONARY } from "./dictionary.js";
export {
  FourEyesComparator,
  type ComparatorMode,
  type ComparatorResult,
  type FourEyesComparatorProps,
} from "./FourEyesComparator.js";

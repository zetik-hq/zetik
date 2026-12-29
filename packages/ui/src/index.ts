export { Badge, type BadgeProps } from "./components/badge.js";
export { Button, type ButtonProps } from "./components/button.js";
export {
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogOverlay,
  DialogPortal,
  DialogTitle,
  DialogTrigger,
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Switch,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from "./components/primitives.js";
export { SurfaceCard, type SurfaceCardProps } from "./components/surface-card.js";
export {
  ZETIK_LOGO_PATHS,
  ZetikLogo,
  type ZetikLogoProps,
  type ZetikLogoSize,
  type ZetikLogoVariant,
} from "./components/zetik-logo.js";
export {
  I18nProvider,
  LanguageSwitcher,
  createTranslator,
  resolveInitialLocale,
  useI18n,
  useLocale,
  useOptionalLocale,
  type I18nProviderProps,
  type LanguageSwitcherProps,
  type Locale,
  type TranslationDictionary,
  type TranslationParams,
} from "./i18n/index.js";
export { cn } from "./lib/cn.js";
export { buildLocalizedDocsUrl } from "./lib/docs-url.js";
export { trimChars, trimEndChars } from "./lib/trim-chars.js";
export {
  normalizeHidScanPayload,
  normalizeKeyboardWedgePayload,
  type HidScanNormalizationResult,
  type NormalizeHidScanOptions,
} from "./hidScanner.js";
export {
  THEME_STORAGE_KEY,
  ThemeProvider,
  ThemeToggle,
  useTheme,
  type ThemeMode,
  type ThemeProviderProps,
  type ThemeToggleProps,
} from "./theme/index.js";

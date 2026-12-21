import { useId } from "react";
import { Badge, useI18n } from "@zetik/ui";
import type { VariableSpec } from "@zetik/wasm-client";
import { STUDIO_DICTIONARY } from "../../i18n/studio-dictionary.js";
import { EMPTY_VARIABLES } from "../../lib/erp-variables.js";
import { useStudioStore, useStudioStoreApi } from "../../store/StudioStoreProvider.js";

function coerceLiveValue(spec: VariableSpec, raw: string): unknown {
  if (spec.type === "int") {
    const trimmed = raw.trim();
    if (/^-?\d+$/.test(trimmed)) {
      const parsed = Number.parseInt(trimmed, 10);
      if (Number.isSafeInteger(parsed)) {
        return parsed;
      }
    }
  }
  return raw;
}

function isMultilineVariable(name: string, spec: VariableSpec): boolean {
  return spec.type === "string" && ((spec.max_length ?? 0) > 80 || /ingredient/i.test(name));
}

/**
 * Pinned Live Variables panel rendered beneath the Active Layers stack.
 * Edits mutate `sampleData` directly so the local zetik-wasm thermal preview updates immediately.
 */
export function LiveVariablesSection() {
  const { t } = useI18n(STUDIO_DICTIONARY);
  const idPrefix = useId();
  const storeApi = useStudioStoreApi();
  const variables = useStudioStore((s) => s.document.variables ?? EMPTY_VARIABLES);
  const sampleData = useStudioStore((s) => s.sampleData);
  const requiredFlags = useStudioStore((s) => s.variableRequiredFlags);

  const entries = Object.entries(variables);

  const handleChange = (name: string, spec: VariableSpec, raw: string) => {
    const state = storeApi.getState();
    state.setSampleData({
      ...state.sampleData,
      [name]: coerceLiveValue(spec, raw),
    });
  };

  return (
    <section
      data-testid="studio-live-variables"
      aria-label={t("liveVariablesHeading")}
      className="flex max-h-[50%] shrink-0 flex-col border-t border-[var(--border-subtle)] bg-[var(--surface-1)]"
    >
      <div className="flex items-center justify-between border-b border-[var(--border-subtle)] px-3 py-2">
        <h2 className="text-[11px] font-semibold uppercase tracking-wide text-[var(--text-primary)]">
          {t("liveVariablesHeading")}
        </h2>
        <Badge variant="neutral">{entries.length}</Badge>
      </div>

      <div className="flex flex-col gap-2 overflow-y-auto p-3">
        {entries.length === 0 ? (
          <p className="rounded-[var(--radius-control)] border border-dashed border-[var(--border-subtle)] p-2.5 text-[11px] text-[var(--text-muted)]">
            {t("liveVariablesEmpty")}
          </p>
        ) : (
          entries.map(([name, spec]) => {
            const inputId = `${idPrefix}-${name}`;
            const rawValue = sampleData[name];
            const stringValue =
              rawValue === undefined || rawValue === null ? "" : String(rawValue);
            const isRequired = requiredFlags[name] ?? true;
            const multiline = isMultilineVariable(name, spec);

            return (
              <label key={name} htmlFor={inputId} className="flex flex-col gap-1">
                <span className="flex items-center justify-between gap-2 text-[11px]">
                  <span className="font-mono font-medium uppercase tracking-wide text-[var(--text-secondary)]">
                    {name}
                    {isRequired && (
                      <span
                        aria-hidden="true"
                        className="ml-0.5 text-[var(--color-thermal-orange-text)]"
                      >
                        *
                      </span>
                    )}
                  </span>
                  <span className="font-mono text-[10px] text-[var(--text-muted)]">
                    {spec.type}
                  </span>
                </span>

                {multiline ? (
                  <textarea
                    id={inputId}
                    rows={2}
                    data-testid={`live-variable-input-${name}`}
                    value={stringValue}
                    spellCheck={false}
                    onChange={(event) => handleChange(name, spec, event.target.value)}
                    className="w-full resize-none rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-2)] px-2 py-1 font-mono text-[11px] leading-snug text-[var(--text-primary)] placeholder:text-[var(--text-muted)] focus:border-[var(--focus-ring)]"
                  />
                ) : (
                  <input
                    id={inputId}
                    type="text"
                    inputMode={spec.type === "int" ? "numeric" : "text"}
                    data-testid={`live-variable-input-${name}`}
                    value={stringValue}
                    spellCheck={false}
                    onChange={(event) => handleChange(name, spec, event.target.value)}
                    className="h-7 w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-2)] px-2 font-mono text-[11px] text-[var(--text-primary)] placeholder:text-[var(--text-muted)] focus:border-[var(--focus-ring)]"
                  />
                )}
              </label>
            );
          })
        )}
      </div>
    </section>
  );
}

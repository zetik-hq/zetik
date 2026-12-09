import { useEffect, useId, useState, type KeyboardEvent } from "react";
import { ShieldAlert } from "lucide-react";
import { useI18n } from "@zetik/ui";
import type { EpcOutcome, LabelDocument, RfidScheme, RfidSpec } from "@zetik/wasm-client";
import { RIGHT_INSPECTOR_DICTIONARY } from "../../i18n/right-inspector-dictionary.js";
import { useStudioStore } from "../../store/StudioStoreProvider.js";

const RFID_SCHEMES: readonly { value: RfidScheme; label: string }[] = [
  { value: "sgtin_96", label: "SGTIN-96" },
  { value: "sscc_96", label: "SSCC-96" },
  { value: "raw_hex", label: "Raw hex" },
];

const FILTER_VALUES = [0, 1, 2, 3, 4, 5, 6, 7] as const;

const KNOWN_ERROR_CODES = [
  "missing_company_prefix",
  "serial_expression",
  "missing_gtin_variable",
  "ambiguous_gtin_variable",
  "missing_gtin_value",
  "serial_leading_zero",
  "serial_too_large",
  "serial_non_numeric",
  "invalid_gtin",
  "invalid_epc",
] as const;

type KnownErrorCode = (typeof KNOWN_ERROR_CODES)[number];

function isKnownErrorCode(code: string): code is KnownErrorCode {
  return (KNOWN_ERROR_CODES as readonly string[]).includes(code);
}

const INPUT_CLASS =
  "h-7 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 text-xs text-[var(--text-primary)]";

/**
 * Applies an RFID patch and bumps `ir_version` to "1.1" once a non-zero filter or an EPC lock is
 * set. Default values are dropped so an untouched document keeps serializing as IR 1.0.
 */
function patchRfid(doc: LabelDocument, patch: Partial<RfidSpec>): LabelDocument {
  if (!doc.rfid) {
    return doc;
  }
  const rfid: RfidSpec = { ...doc.rfid, ...patch };
  if (rfid.filter_value === 0) {
    delete rfid.filter_value;
  }
  if (rfid.lock_epc === false) {
    delete rfid.lock_epc;
  }
  const needsV11 = (rfid.filter_value ?? 0) !== 0 || rfid.lock_epc === true;
  return {
    ...doc,
    ir_version: needsV11 ? "1.1" : doc.ir_version,
    rfid,
  };
}

interface CommitTextInputProps {
  label: string;
  value: string;
  mono?: boolean;
  testId: string;
  onCommit: (value: string) => void;
}

/** Text input that commits on blur or Enter so one edit is one Undo step. */
function CommitTextInput({ label, value, mono, testId, onCommit }: CommitTextInputProps) {
  const id = useId();
  const [draft, setDraft] = useState(value);
  useEffect(() => setDraft(value), [value]);

  const commit = () => {
    if (draft !== value) {
      onCommit(draft);
    }
  };
  const handleKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === "Enter") {
      commit();
    }
  };

  return (
    <label htmlFor={id} className="flex flex-col gap-1">
      <span className="text-[11px] text-[var(--text-muted)]">{label}</span>
      <input
        id={id}
        type="text"
        data-testid={testId}
        value={draft}
        spellCheck={false}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={commit}
        onKeyDown={handleKeyDown}
        className={`${INPUT_CLASS} ${mono ? "font-mono" : ""}`}
      />
    </label>
  );
}

/**
 * RFID EPC editor: scheme, GS1 company prefix, serial expression and filter value, with a live
 * EPC hex and pure identity URI preview resolved by the Wasm engine. An invalid EPC shows inline
 * and blocks export.
 */
export function RfidSection() {
  const { t } = useI18n(RIGHT_INSPECTOR_DICTIONARY);
  const document = useStudioStore((s) => s.document);
  const rfidEpc = useStudioStore((s) => s.rfidEpc);
  const setDocument = useStudioStore((s) => s.setDocument);
  const rfid = document.rfid;
  const schemeId = useId();
  const filterId = useId();
  const lockId = useId();

  if (!rfid) {
    return null;
  }

  const update = (patch: Partial<RfidSpec>) => setDocument(patchRfid(document, patch));
  const usesPrefix = rfid.scheme !== "raw_hex";

  return (
    <section data-testid="inspector-rfid-section" className="flex flex-col gap-2">
      <h3 className="text-[11px] font-semibold uppercase tracking-wide text-[var(--text-muted)]">
        {t("sectionRfid")}
      </h3>

      <div className="flex flex-col gap-2.5 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] p-2.5">
        <div className="grid grid-cols-2 gap-2">
          <label htmlFor={schemeId} className="flex flex-col gap-1">
            <span className="text-[11px] text-[var(--text-muted)]">{t("labelRfidScheme")}</span>
            <select
              id={schemeId}
              data-testid="rfid-scheme-select"
              value={rfid.scheme}
              onChange={(e) => update({ scheme: e.target.value as RfidScheme })}
              className={INPUT_CLASS}
            >
              {RFID_SCHEMES.map((scheme) => (
                <option key={scheme.value} value={scheme.value}>
                  {scheme.label}
                </option>
              ))}
            </select>
          </label>

          <label htmlFor={filterId} className="flex flex-col gap-1">
            <span className="text-[11px] text-[var(--text-muted)]">
              {t("labelRfidFilterValue")}
            </span>
            <select
              id={filterId}
              data-testid="rfid-filter-select"
              value={rfid.filter_value ?? 0}
              disabled={!usesPrefix}
              onChange={(e) => update({ filter_value: Number(e.target.value) })}
              className={`${INPUT_CLASS} font-mono`}
            >
              {FILTER_VALUES.map((value) => (
                <option key={value} value={value}>
                  {value}
                </option>
              ))}
            </select>
          </label>
        </div>

        {usesPrefix && (
          <CommitTextInput
            label={t("labelRfidCompanyPrefix")}
            value={rfid.gs1_company_prefix ?? ""}
            mono
            testId="rfid-company-prefix-input"
            onCommit={(value) => update({ gs1_company_prefix: value.trim() })}
          />
        )}

        <CommitTextInput
          label={t("labelRfidSerialExpr")}
          value={rfid.serial_expr}
          mono
          testId="rfid-serial-expr-input"
          onCommit={(serial_expr) => update({ serial_expr })}
        />

        <div className="flex flex-col gap-0.5">
          <label htmlFor={lockId} className="flex items-center gap-2 text-xs text-[var(--text-primary)]">
            <input
              id={lockId}
              type="checkbox"
              data-testid="rfid-lock-epc-toggle"
              aria-describedby={`${lockId}-hint`}
              checked={rfid.lock_epc ?? false}
              onChange={(e) => update({ lock_epc: e.target.checked })}
            />
            <span>{t("labelRfidLockEpc")}</span>
          </label>
          <p id={`${lockId}-hint`} className="pl-5 text-[11px] text-[var(--text-muted)]">
            {t("rfidLockEpcHint")}
          </p>
        </div>

        <RfidEpcPreview outcome={rfidEpc} />
      </div>
    </section>
  );
}

function RfidEpcPreview({ outcome }: { outcome: EpcOutcome | null }) {
  const { t } = useI18n(RIGHT_INSPECTOR_DICTIONARY);

  if (outcome === null) {
    return (
      <p className="text-[11px] text-[var(--text-muted)]" data-testid="rfid-epc-pending">
        {t("rfidPending")}
      </p>
    );
  }

  if (outcome.status === "invalid") {
    const summary = isKnownErrorCode(outcome.code)
      ? t(`rfidError_${outcome.code}`)
      : t("rfidError_unknown");
    return (
      <div
        role="alert"
        data-testid="rfid-epc-error"
        data-code={outcome.code}
        className="flex flex-col gap-1 rounded-[var(--radius-inner)] border border-[var(--color-safety-red)] bg-[var(--color-safety-red)]/12 p-2 text-xs text-[var(--color-safety-red)]"
      >
        <div className="flex items-center gap-1.5 font-semibold">
          <ShieldAlert className="h-4 w-4 shrink-0" strokeWidth={2} />
          <span>{summary}</span>
        </div>
        <p className="break-all font-mono text-[11px] opacity-90">{outcome.message}</p>
        <p className="text-[11px] opacity-90">{t("rfidBlockingNotice")}</p>
      </div>
    );
  }

  return (
    <dl className="flex flex-col gap-1.5 border-t border-[var(--border-subtle)] pt-2 text-[11px]">
      <div className="flex flex-col gap-0.5">
        <dt className="text-[var(--text-muted)]">{t("rfidEpcHexLabel")}</dt>
        <dd data-testid="rfid-epc-hex" className="break-all font-mono text-[var(--text-primary)]">
          {outcome.epc_hex}
        </dd>
      </div>
      {outcome.pure_identity_uri !== null && (
        <div className="flex flex-col gap-0.5">
          <dt className="text-[var(--text-muted)]">{t("rfidPureUriLabel")}</dt>
          <dd
            data-testid="rfid-epc-pure-uri"
            className="break-all font-mono text-[var(--text-primary)]"
          >
            {outcome.pure_identity_uri}
          </dd>
        </div>
      )}
      {outcome.tag_uri !== null && (
        <div className="flex flex-col gap-0.5">
          <dt className="text-[var(--text-muted)]">{t("rfidTagUriLabel")}</dt>
          <dd data-testid="rfid-epc-tag-uri" className="break-all font-mono text-[var(--text-secondary)]">
            {outcome.tag_uri}
          </dd>
        </div>
      )}
    </dl>
  );
}

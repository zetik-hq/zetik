import { useState } from "react";
import { Link2, Pencil, Plus, Trash2 } from "lucide-react";
import { Badge, Button, useI18n } from "@zetik/ui";
import type { VariableSpec } from "@zetik/wasm-client";
import { STUDIO_DICTIONARY } from "../../i18n/studio-dictionary.js";
import {
  EMPTY_VARIABLES,
  bindVariableToLayer,
  removeErpVariable,
  upsertErpVariable,
  validateVariableName,
  type ErpVariableType,
} from "../../lib/erp-variables.js";
import { useStudioStore, useStudioStoreApi } from "../../store/StudioStoreProvider.js";

function buildVariableSpec(input: {
  type: ErpVariableType;
  maxLength: string;
  minVal: string;
  maxVal: string;
  poolId: string;
}): VariableSpec {
  switch (input.type) {
    case "string": {
      const spec: { type: "string"; max_length?: number } = { type: "string" };
      const parsed = Number.parseInt(input.maxLength, 10);
      if (!Number.isNaN(parsed) && parsed > 0) {
        spec.max_length = parsed;
      }
      return spec;
    }
    case "int": {
      const spec: { type: "int"; min?: number; max?: number } = { type: "int" };
      const min = Number.parseInt(input.minVal, 10);
      const max = Number.parseInt(input.maxVal, 10);
      if (!Number.isNaN(min)) {
        spec.min = min;
      }
      if (!Number.isNaN(max)) {
        spec.max = max;
      }
      return spec;
    }
    case "date":
      return { type: "date" };
    case "gs1_gtin14":
      return { type: "gs1_gtin14" };
    case "counter_ref":
      return { type: "counter_ref", pool_id: input.poolId.trim() || "default_pool" };
  }
}

/** ERP Variables manager: define, edit, remove typed input variables and quick-bind to selected layers. */
export function ErpVariablesTab() {
  const { t } = useI18n(STUDIO_DICTIONARY);
  const storeApi = useStudioStoreApi();
  const variables = useStudioStore((s) => s.document.variables ?? EMPTY_VARIABLES);
  const sampleData = useStudioStore((s) => s.sampleData);
  const selectedLayerIds = useStudioStore((s) => s.selectedLayerIds);
  const layers = useStudioStore((s) => s.document.layers);

  // Required/optional flag kept outside LabelDocument to satisfy serde(deny_unknown_fields),
  // persisted in StudioStore + IndexedDB draft metadata across tab switches and reloads.
  const requiredFlags = useStudioStore((s) => s.variableRequiredFlags);
  const [showForm, setShowForm] = useState(false);
  const [editingName, setEditingName] = useState<string | null>(null);

  const [varName, setVarName] = useState("");
  const [varType, setVarType] = useState<ErpVariableType>("string");
  const [sampleValue, setSampleValue] = useState("");
  const [required, setRequired] = useState(true);
  const [maxLength, setMaxLength] = useState("64");
  const [minVal, setMinVal] = useState("");
  const [maxVal, setMaxVal] = useState("");
  const [poolId, setPoolId] = useState("serial_pool");
  const [formError, setFormError] = useState<string | null>(null);

  const selectedLayer =
    selectedLayerIds.length === 1
      ? (layers.find((l) => l.layer_id === selectedLayerIds[0]) ?? null)
      : null;

  const canBindSelected =
    selectedLayer !== null &&
    (selectedLayer.type === "rich_text" ||
      selectedLayer.type === "barcode_1d" ||
      selectedLayer.type === "barcode_2d" ||
      selectedLayer.type === "dynamic_table");

  const resetForm = () => {
    setVarName("");
    setVarType("string");
    setSampleValue("");
    setRequired(true);
    setMaxLength("64");
    setMinVal("");
    setMaxVal("");
    setPoolId("serial_pool");
    setEditingName(null);
    setFormError(null);
  };

  const handleOpenEdit = (name: string, spec: VariableSpec) => {
    setEditingName(name);
    setVarName(name);
    setVarType(spec.type);
    setSampleValue(String(sampleData[name] ?? ""));
    setRequired(requiredFlags[name] ?? true);
    setMaxLength(spec.type === "string" && spec.max_length ? String(spec.max_length) : "");
    setMinVal(spec.type === "int" && spec.min !== undefined ? String(spec.min) : "");
    setMaxVal(spec.type === "int" && spec.max !== undefined ? String(spec.max) : "");
    setPoolId(spec.type === "counter_ref" ? spec.pool_id : "serial_pool");
    setFormError(null);
    setShowForm(true);
  };

  const handleSave = (event: React.FormEvent) => {
    event.preventDefault();
    const validationError = validateVariableName(varName);
    if (validationError) {
      setFormError(validationError);
      return;
    }

    const spec = buildVariableSpec({
      type: varType,
      maxLength,
      minVal,
      maxVal,
      poolId,
    });

    const state = storeApi.getState();
    let doc = state.document;
    let data = state.sampleData;

    if (editingName && editingName !== varName.trim()) {
      const removed = removeErpVariable(doc, data, editingName);
      doc = removed.nextDocument;
      data = removed.nextSampleData;
      state.removeVariableRequired(editingName);
    }

    const result = upsertErpVariable(doc, data, {
      name: varName.trim(),
      spec,
      sampleValue,
    });

    state.setSampleData(result.nextSampleData);
    state.setDocument(result.nextDocument);
    state.setVariableRequired(varName.trim(), required);
    resetForm();
    setShowForm(false);
  };

  const handleDelete = (name: string) => {
    const state = storeApi.getState();
    const result = removeErpVariable(state.document, state.sampleData, name);
    state.setSampleData(result.nextSampleData);
    state.setDocument(result.nextDocument);
    state.removeVariableRequired(name);
  };

  const handleBind = (name: string, spec: VariableSpec) => {
    if (!selectedLayer) {
      return;
    }
    const state = storeApi.getState();
    state.updateLayer(selectedLayer.layer_id, (layer) => bindVariableToLayer(layer, name, spec));
  };

  const entries = Object.entries(variables);

  return (
    <div className="flex flex-1 flex-col gap-3 overflow-y-auto p-3">
      <div className="flex items-center justify-between">
        <div className="flex items-center gap-1.5">
          <span className="text-xs font-semibold text-[var(--text-primary)]">
            {t("variablesHeading")}
          </span>
          <Badge variant="neutral">{entries.length}</Badge>
        </div>
        <Button
          type="button"
          size="sm"
          variant="secondary"
          data-testid="variable-new-toggle"
          onClick={() => {
            if (showForm) {
              resetForm();
              setShowForm(false);
            } else {
              resetForm();
              setShowForm(true);
            }
          }}
          className="h-6 gap-1 px-2 text-[11px]"
        >
          <Plus className="h-3 w-3" strokeWidth={1.75} />
          {showForm ? t("variablesCancel") : t("variablesNew")}
        </Button>
      </div>

      {showForm && (
        <form
          onSubmit={handleSave}
          className="flex flex-col gap-2 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] p-2.5 text-xs"
        >
          <label className="flex flex-col gap-1">
            <span className="text-[11px] text-[var(--text-muted)]">{t("variablesNameLabel")}</span>
            <input
              type="text"
              value={varName}
              onChange={(e) => setVarName(e.target.value)}
              className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 py-1 font-mono text-xs"
            />
          </label>

          <label className="flex flex-col gap-1">
            <span className="text-[11px] text-[var(--text-muted)]">{t("variablesTypeLabel")}</span>
            <select
              value={varType}
              onChange={(e) => setVarType(e.target.value as ErpVariableType)}
              className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 py-1 font-mono text-xs"
            >
              <option value="string">string</option>
              <option value="int">int</option>
              <option value="date">date</option>
              <option value="gs1_gtin14">gs1_gtin14</option>
              <option value="counter_ref">counter_ref</option>
            </select>
          </label>

          <label className="flex flex-col gap-1">
            <span className="text-[11px] text-[var(--text-muted)]">
              {t("variablesSampleLabel")}
            </span>
            <input
              type="text"
              value={sampleValue}
              onChange={(e) => setSampleValue(e.target.value)}
              className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 py-1 font-mono text-xs"
            />
          </label>

          {varType === "string" && (
            <label className="flex flex-col gap-1">
              <span className="text-[11px] text-[var(--text-muted)]">
                {t("variablesMaxLengthLabel")}
              </span>
              <input
                type="number"
                min={1}
                value={maxLength}
                onChange={(e) => setMaxLength(e.target.value)}
                className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 py-1 font-mono text-xs"
              />
            </label>
          )}

          {varType === "int" && (
            <div className="grid grid-cols-2 gap-2">
              <label className="flex flex-col gap-1">
                <span className="text-[11px] text-[var(--text-muted)]">
                  {t("variablesMinLabel")}
                </span>
                <input
                  type="number"
                  value={minVal}
                  onChange={(e) => setMinVal(e.target.value)}
                  className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 py-1 font-mono text-xs"
                />
              </label>
              <label className="flex flex-col gap-1">
                <span className="text-[11px] text-[var(--text-muted)]">
                  {t("variablesMaxLabel")}
                </span>
                <input
                  type="number"
                  value={maxVal}
                  onChange={(e) => setMaxVal(e.target.value)}
                  className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 py-1 font-mono text-xs"
                />
              </label>
            </div>
          )}

          {varType === "counter_ref" && (
            <label className="flex flex-col gap-1">
              <span className="text-[11px] text-[var(--text-muted)]">
                {t("variablesPoolIdLabel")}
              </span>
              <input
                type="text"
                value={poolId}
                onChange={(e) => setPoolId(e.target.value)}
                className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 py-1 font-mono text-xs"
              />
            </label>
          )}

          <label className="flex items-center gap-2 text-[11px] text-[var(--text-secondary)]">
            <input
              type="checkbox"
              checked={required}
              onChange={(e) => setRequired(e.target.checked)}
            />
            {t("variablesRequiredLabel")}
          </label>

          {formError && (
            <p role="alert" className="text-[11px] text-[var(--color-safety-red-text)]">
              {formError}
            </p>
          )}

          <Button
            type="submit"
            size="sm"
            variant="primary"
            data-testid="variable-save-submit"
            className="h-7 text-xs"
          >
            {t("variablesSave")}
          </Button>
        </form>
      )}

      {!canBindSelected && (
        <p className="text-[11px] text-[var(--text-muted)]">{t("variablesNoSelectionHint")}</p>
      )}

      {entries.length === 0 ? (
        <p className="rounded-[var(--radius-inner)] border border-dashed border-[var(--border-subtle)] p-3 text-center text-xs text-[var(--text-muted)]">
          {t("variablesEmpty")}
        </p>
      ) : (
        <ul className="flex flex-col gap-1.5" role="list">
          {entries.map(([name, spec]) => {
            const sample = sampleData[name];
            const isRequired = requiredFlags[name] ?? true;
            return (
              <li
                key={name}
                data-testid={`erp-variable-${name}`}
                className="flex flex-col gap-1.5 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] p-2"
              >
                <div className="flex items-center justify-between gap-1">
                  <span className="truncate font-mono text-xs font-semibold text-[var(--text-primary)]">
                    {name}
                  </span>
                  <div className="flex items-center gap-1">
                    <Badge variant="neutral">{spec.type}</Badge>
                    {isRequired && <span className="font-mono text-[9px] text-[var(--color-thermal-orange-text)]">*</span>}
                  </div>
                </div>

                <div className="truncate font-mono text-[10px] text-[var(--text-muted)]">
                  {sample !== undefined ? String(sample) : "—"}
                </div>

                <div className="flex items-center gap-1">
                  <Button
                    type="button"
                    size="sm"
                    variant="secondary"
                    data-testid={`variable-bind-${name}`}
                    disabled={!canBindSelected}
                    onClick={() => handleBind(name, spec)}
                    className="h-6 flex-1 gap-1 px-2 text-[11px]"
                  >
                    <Link2 className="h-3 w-3" strokeWidth={1.75} />
                    {t("variablesBind")}
                  </Button>
                  <Button
                    type="button"
                    size="sm"
                    variant="ghost"
                    data-testid={`variable-edit-${name}`}
                    aria-label={t("variablesEdit")}
                    onClick={() => handleOpenEdit(name, spec)}
                    className="h-6 w-6 p-0"
                  >
                    <Pencil className="h-3 w-3" strokeWidth={1.75} />
                  </Button>
                  <Button
                    type="button"
                    size="sm"
                    variant="ghost"
                    data-testid={`variable-delete-${name}`}
                    aria-label={t("variablesDelete")}
                    onClick={() => handleDelete(name)}
                    className="h-6 w-6 p-0"
                  >
                    <Trash2 className="h-3 w-3" strokeWidth={1.75} />
                  </Button>
                </div>
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}

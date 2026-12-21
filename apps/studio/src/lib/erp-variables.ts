import type { LabelDocument, LabelLayer, VariableSpec } from "@zetik/wasm-client";

export type ErpVariableType = VariableSpec["type"];

/** Shared frozen fallback so Zustand selectors never allocate a fresh object per snapshot. */
export const EMPTY_VARIABLES: Readonly<Record<string, VariableSpec>> = Object.freeze({});

export interface UpsertErpVariableInput {
  name: string;
  spec: VariableSpec;
  sampleValue: string;
}

export interface ErpVariableMutationResult {
  nextDocument: LabelDocument;
  nextSampleData: Record<string, unknown>;
}

const VALID_VAR_NAME = /^[a-zA-Z_][a-zA-Z0-9_]*$/;

/** Validates an ERP variable identifier for Zetik IR and DSL compatibility. */
export function validateVariableName(name: string): string | null {
  const trimmed = name.trim();
  if (trimmed.length === 0) {
    return "Variable name is required.";
  }
  if (!VALID_VAR_NAME.test(trimmed)) {
    return "Use letters, digits, and underscores (cannot start with a digit).";
  }
  return null;
}

function coerceSampleValue(spec: VariableSpec, rawValue: string): unknown {
  const trimmed = rawValue.trim();
  if (spec.type === "int") {
    const parsed = Number.parseInt(trimmed, 10);
    return Number.isNaN(parsed) ? 0 : parsed;
  }
  return trimmed;
}

/** Creates or updates a typed ERP variable in `LabelDocument.variables` and its sample value. */
export function upsertErpVariable(
  document: LabelDocument,
  sampleData: Record<string, unknown>,
  input: UpsertErpVariableInput,
): ErpVariableMutationResult {
  const name = input.name.trim();
  const nextVariables: Record<string, VariableSpec> = {
    ...(document.variables ? structuredClone(document.variables) : {}),
    [name]: structuredClone(input.spec),
  };

  const nextSampleData: Record<string, unknown> = structuredClone(sampleData);
  nextSampleData[name] = coerceSampleValue(input.spec, input.sampleValue);

  const nextDocument: LabelDocument = {
    ...structuredClone(document),
    variables: nextVariables,
  };

  return { nextDocument, nextSampleData };
}

/** Removes an ERP variable from `LabelDocument.variables` and `sampleData`. */
export function removeErpVariable(
  document: LabelDocument,
  sampleData: Record<string, unknown>,
  name: string,
): ErpVariableMutationResult {
  const nextVariables: Record<string, VariableSpec> = Object.fromEntries(
    Object.entries(document.variables ?? {})
      .filter(([key]) => key !== name)
      .map(([key, spec]) => [key, structuredClone(spec)]),
  );

  const nextSampleData: Record<string, unknown> = Object.fromEntries(
    Object.entries(sampleData)
      .filter(([key]) => key !== name)
      .map(([key, value]) => [key, structuredClone(value)]),
  );

  const nextDocument: LabelDocument = {
    ...structuredClone(document),
    variables: nextVariables,
  };

  return { nextDocument, nextSampleData };
}

/** Binds an ERP variable identifier to a compatible Zetik IR layer. */
export function bindVariableToLayer(
  layer: LabelLayer,
  variableName: string,
  variableSpec: VariableSpec,
): LabelLayer {
  const next = structuredClone(layer);

  if (next.type === "rich_text") {
    next.text_expr = variableName;
    return next;
  }

  if (next.type === "dynamic_table") {
    next.source_var = variableName;
    return next;
  }

  if (next.type === "barcode_1d" || next.type === "barcode_2d") {
    if (next.gs1_elements && next.gs1_elements.length > 0) {
      const targetAi = variableSpec.type === "gs1_gtin14" ? "01" : "10";
      const matchIndex = next.gs1_elements.findIndex((el) => el.ai === targetAi);
      const indexToUpdate = matchIndex >= 0 ? matchIndex : next.gs1_elements.length - 1;
      const target = next.gs1_elements[indexToUpdate];
      if (target) {
        target.expr = variableName;
      }
      return next;
    }
    next.data_expr = variableName;
    return next;
  }

  return next;
}

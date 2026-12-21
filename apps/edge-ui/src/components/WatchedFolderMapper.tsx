import { useState } from "react";
import {
  FileSpreadsheet,
  FolderSync,
  Plus,
  Save,
  Trash2,
  Upload,
} from "lucide-react";
import { Badge, Button, SurfaceCard } from "@zetik/ui";
import type { CreateWatchedFolderInput } from "../api.js";
import type {
  PoolOverview,
  SamplePreviewRequest,
  SamplePreviewResult,
  TemplateRecord,
  WatchedFileFormat,
  WatchedFolderRuleRecord,
} from "../types.js";

export interface WatchedFolderMapperProps {
  rules: WatchedFolderRuleRecord[];
  pools: PoolOverview[];
  templates: TemplateRecord[];
  onPreview: (req: SamplePreviewRequest) => Promise<SamplePreviewResult>;
  onCreateRule: (input: CreateWatchedFolderInput) => Promise<WatchedFolderRuleRecord>;
  onToggleRule: (rule: WatchedFolderRuleRecord) => Promise<void>;
  onDeleteRule: (id: string) => Promise<void>;
}

const DEFAULT_TEMPLATE_VARS = ["gtin", "lot", "expiry", "sscc"];

function inferFormatFromFilename(fileName: string): WatchedFileFormat {
  const lower = fileName.toLowerCase();
  if (lower.endsWith(".xml")) return "XML";
  if (lower.endsWith(".txt")) return "TXT";
  return "CSV";
}

/** No-code Watched Folder sample dropper, visual field mapper, and rule persistence manager. */
export function WatchedFolderMapper({
  rules,
  pools,
  templates,
  onPreview,
  onCreateRule,
  onToggleRule,
  onDeleteRule,
}: WatchedFolderMapperProps) {
  const [ruleName, setRuleName] = useState("");
  const [directoryPath, setDirectoryPath] = useState("/var/spool/zetik/erp-drop");
  const [fileFormat, setFileFormat] = useState<WatchedFileFormat>("CSV");
  const [delimiter, setDelimiter] = useState(",");
  const [hasHeaders, setHasHeaders] = useState(true);
  const [xmlRecordPath, setXmlRecordPath] = useState("");
  const [templateId, setTemplateId] = useState(templates[0]?.id ?? "tpl-shipping");
  const [poolId, setPoolId] = useState(pools[0]?.pool.id ?? "pool-dock-1");
  const [enabled, setEnabled] = useState(true);

  const [sampleContent, setSampleContent] = useState("");
  const [sampleFilename, setSampleFilename] = useState<string | null>(null);
  const [preview, setPreview] = useState<SamplePreviewResult | null>(null);
  const [templateVars, setTemplateVars] = useState<string[]>(DEFAULT_TEMPLATE_VARS);
  const [newVarName, setNewVarName] = useState("");
  const [mappings, setMappings] = useState<Record<string, string>>({});
  const [quantityField, setQuantityField] = useState("");

  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [successMsg, setSuccessMsg] = useState<string | null>(null);

  const runPreview = async (
    content: string,
    format: WatchedFileFormat,
    delim: string,
    headers: boolean,
    xmlPath: string,
  ) => {
    if (!content.trim()) return;
    setBusy(true);
    setError(null);
    setSuccessMsg(null);
    try {
      const result = await onPreview({
        file_format: format,
        sample_content: content,
        delimiter: format === "XML" ? null : delim.slice(0, 1) || null,
        has_headers: headers,
        xml_record_path: format === "XML" && xmlPath.trim() ? xmlPath.trim() : null,
      });
      setPreview(result);

      // Auto-suggest exact/case-insensitive matches for known template variables.
      const autoMapped: Record<string, string> = {};
      for (const variable of templateVars) {
        const match = result.detected_fields.find(
          (f) => f.toLowerCase() === variable.toLowerCase(),
        );
        if (match) {
          autoMapped[variable] = match;
        }
      }
      setMappings(autoMapped);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Failed to parse sample file");
    } finally {
      setBusy(false);
    }
  };

  const handleFileSelected = async (file: File) => {
    const inferred = inferFormatFromFilename(file.name);
    const text = await file.text();
    setSampleFilename(file.name);
    setFileFormat(inferred);
    setSampleContent(text);
    await runPreview(text, inferred, delimiter, hasHeaders, xmlRecordPath);
  };

  const handleDrop = (e: React.DragEvent<HTMLDivElement>) => {
    e.preventDefault();
    const file = e.dataTransfer.files[0];
    if (file) {
      void handleFileSelected(file);
    }
  };

  const handleAddTemplateVar = () => {
    const trimmed = newVarName.trim();
    if (!trimmed || templateVars.includes(trimmed)) return;
    setTemplateVars((prev) => [...prev, trimmed]);
    setNewVarName("");
  };

  const handleSaveRule = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    setSuccessMsg(null);

    const activeMappings: Record<string, string> = {};
    for (const [k, v] of Object.entries(mappings)) {
      if (v.trim()) {
        activeMappings[k] = v.trim();
      }
    }

    if (Object.keys(activeMappings).length === 0) {
      setError("Map at least one detected field to a template variable before saving.");
      return;
    }

    setBusy(true);
    try {
      const created = await onCreateRule({
        name: ruleName.trim(),
        directory_path: directoryPath.trim(),
        file_format: fileFormat,
        template_id: templateId.trim(),
        pool_id: poolId.trim(),
        enabled,
        field_mapping: {
          mappings: activeMappings,
          delimiter: fileFormat === "XML" ? null : delimiter.slice(0, 1) || null,
          has_headers: hasHeaders,
          xml_record_path:
            fileFormat === "XML" && xmlRecordPath.trim()
              ? xmlRecordPath.trim()
              : null,
          quantity_field: quantityField.trim() || null,
        },
      });
      setSuccessMsg(`Saved and activated Watched Folder rule "${created.name}".`);
      setRuleName("");
    } catch (err) {
      setError(err instanceof Error ? err.message : "Failed to save rule");
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="grid gap-4 lg:grid-cols-12">
      <SurfaceCard elevation={1} className="space-y-4 lg:col-span-7">
        <div className="flex items-center justify-between gap-2 border-b border-[var(--border-subtle)] pb-3">
          <div>
            <h2 className="flex items-center gap-2 text-base font-semibold text-[var(--text-primary)]">
              <FileSpreadsheet className="h-4 w-4 text-[var(--color-thermal-orange-text)]" />
              No-Code Watched Folder Visual Mapper
            </h2>
            <p className="mt-0.5 text-xs text-[var(--text-muted)]">
              Drop a sample CSV, XML, or TXT ERP export to extract columns and bind them
              to label template variables.
            </p>
          </div>
          <Badge variant="neutral">{fileFormat}</Badge>
        </div>

        {/* Sample file dropzone */}
        <div
          onDragOver={(e) => e.preventDefault()}
          onDrop={handleDrop}
          data-testid="sample-dropzone"
          className="rounded-[var(--radius-inner)] border-2 border-dashed border-[var(--border-strong)] bg-[var(--surface-2)] p-4 text-center"
        >
          <Upload className="mx-auto h-6 w-6 text-[var(--text-muted)]" />
          <p className="mt-1 text-xs font-medium text-[var(--text-primary)]">
            {sampleFilename
              ? `Loaded sample: ${sampleFilename}`
              : "Drag & drop a sample .csv, .xml, or .txt file here"}
          </p>
          <div className="mt-2 flex flex-wrap items-center justify-center gap-2">
            <label className="inline-flex cursor-pointer items-center gap-1.5 rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-1)] px-3 py-1.5 text-xs font-medium text-[var(--text-primary)] hover:bg-[var(--surface-0)]">
              <span>Choose Sample File</span>
              <input
                type="file"
                accept=".csv,.xml,.txt"
                data-testid="sample-file-input"
                className="sr-only"
                onChange={(e) => {
                  const file = e.target.files?.[0];
                  if (file) {
                    void handleFileSelected(file);
                  }
                }}
              />
            </label>
          </div>
        </div>

        {/* Parser options & sample paste box */}
        <div className="grid gap-3 sm:grid-cols-3">
          <div className="space-y-1">
            <label
              htmlFor="wf-format"
              className="block text-xs font-medium text-[var(--text-secondary)]"
            >
              File Format
            </label>
            <select
              id="wf-format"
              value={fileFormat}
              onChange={(e) => setFileFormat(e.target.value as WatchedFileFormat)}
              className="w-full rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-1)] px-2.5 py-1.5 font-mono text-xs"
            >
              <option value="CSV">CSV</option>
              <option value="XML">XML</option>
              <option value="TXT">TXT</option>
            </select>
          </div>

          {fileFormat !== "XML" ? (
            <div className="space-y-1">
              <label
                htmlFor="wf-delimiter"
                className="block text-xs font-medium text-[var(--text-secondary)]"
              >
                Delimiter
              </label>
              <input
                id="wf-delimiter"
                type="text"
                maxLength={1}
                value={delimiter}
                onChange={(e) => setDelimiter(e.target.value)}
                className="w-full rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-1)] px-2.5 py-1.5 font-mono text-xs"
              />
            </div>
          ) : (
            <div className="space-y-1">
              <label
                htmlFor="wf-xml-path"
                className="block text-xs font-medium text-[var(--text-secondary)]"
              >
                XML Record Path
              </label>
              <input
                id="wf-xml-path"
                type="text"
                placeholder="orders/order"
                value={xmlRecordPath}
                onChange={(e) => setXmlRecordPath(e.target.value)}
                className="w-full rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-1)] px-2.5 py-1.5 font-mono text-xs"
              />
            </div>
          )}

          <div className="flex items-end">
            <label className="flex items-center gap-2 text-xs text-[var(--text-secondary)]">
              <input
                type="checkbox"
                checked={hasHeaders}
                onChange={(e) => setHasHeaders(e.target.checked)}
              />
              First row has headers
            </label>
          </div>
        </div>

        <div className="space-y-1.5">
          <div className="flex items-center justify-between">
            <label
              htmlFor="wf-sample-text"
              className="text-xs font-medium text-[var(--text-secondary)]"
            >
              Sample Payload
            </label>
            <Button
              type="button"
              size="sm"
              variant="secondary"
              disabled={busy || !sampleContent.trim()}
              onClick={() =>
                void runPreview(
                  sampleContent,
                  fileFormat,
                  delimiter,
                  hasHeaders,
                  xmlRecordPath,
                )
              }
            >
              Extract Fields
            </Button>
          </div>
          <textarea
            id="wf-sample-text"
            rows={4}
            placeholder={"gtin,lot,expiry,qty\n03760123456789,LOT-26A,270630,4"}
            value={sampleContent}
            onChange={(e) => setSampleContent(e.target.value)}
            className="w-full rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-1)] p-2.5 font-mono text-xs"
          />
        </div>

        {/* Visual field mapper */}
        {preview && (
          <div className="space-y-3 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] p-3.5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="text-xs font-semibold text-[var(--text-primary)]">
                Detected Fields ({preview.detected_fields.length}) ·{" "}
                {preview.total_rows} sample row(s)
              </span>
              <div className="flex flex-wrap gap-1">
                {preview.detected_fields.map((field) => (
                  <Badge key={field} variant="neutral">
                    {field}
                  </Badge>
                ))}
              </div>
            </div>

            <div className="space-y-2">
              {templateVars.map((varName) => (
                <div
                  key={varName}
                  className="grid grid-cols-12 items-center gap-2 text-xs"
                >
                  <label
                    htmlFor={`map-${varName}`}
                    className="col-span-4 font-mono font-semibold text-[var(--text-primary)]"
                  >
                    {`{{${varName}}}`}
                  </label>
                  <select
                    id={`map-${varName}`}
                    aria-label={`Map template variable ${varName}`}
                    value={mappings[varName] ?? ""}
                    onChange={(e) =>
                      setMappings((prev) => ({
                        ...prev,
                        [varName]: e.target.value,
                      }))
                    }
                    className="col-span-8 rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-1)] px-2.5 py-1.5 font-mono text-xs"
                  >
                    <option value="">-- unmapped --</option>
                    {preview.detected_fields.map((col) => (
                      <option key={col} value={col}>
                        {col}
                      </option>
                    ))}
                  </select>
                </div>
              ))}
            </div>

            <div className="flex items-center gap-2 pt-1">
              <input
                type="text"
                placeholder="Add custom template variable..."
                value={newVarName}
                onChange={(e) => setNewVarName(e.target.value)}
                className="flex-1 rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-1)] px-2.5 py-1 font-mono text-xs"
              />
              <Button
                type="button"
                size="sm"
                variant="secondary"
                onClick={handleAddTemplateVar}
              >
                <Plus className="h-3.5 w-3.5" />
                Add Variable
              </Button>
            </div>

            <div className="grid grid-cols-12 items-center gap-2 border-t border-[var(--border-subtle)] pt-2 text-xs">
              <label
                htmlFor="wf-qty-field"
                className="col-span-4 text-[var(--text-secondary)]"
              >
                Quantity Field (optional)
              </label>
              <select
                id="wf-qty-field"
                value={quantityField}
                onChange={(e) => setQuantityField(e.target.value)}
                className="col-span-8 rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-1)] px-2.5 py-1.5 font-mono text-xs"
              >
                <option value="">Default (1 label per row)</option>
                {preview.detected_fields.map((col) => (
                  <option key={col} value={col}>
                    {col}
                  </option>
                ))}
              </select>
            </div>
          </div>
        )}

        {/* Rule persistence form */}
        <form
          onSubmit={(e) => void handleSaveRule(e)}
          className="space-y-3 border-t border-[var(--border-subtle)] pt-3"
        >
          <div className="grid gap-3 sm:grid-cols-2">
            <div className="space-y-1">
              <label
                htmlFor="wf-rule-name"
                className="block text-xs font-medium text-[var(--text-secondary)]"
              >
                Rule Name
              </label>
              <input
                id="wf-rule-name"
                type="text"
                required
                placeholder="SAP Shipping Drops"
                value={ruleName}
                onChange={(e) => setRuleName(e.target.value)}
                className="w-full rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-1)] px-2.5 py-1.5 text-xs"
              />
            </div>

            <div className="space-y-1">
              <label
                htmlFor="wf-dir-path"
                className="block text-xs font-medium text-[var(--text-secondary)]"
              >
                Watched Directory Path
              </label>
              <input
                id="wf-dir-path"
                type="text"
                required
                value={directoryPath}
                onChange={(e) => setDirectoryPath(e.target.value)}
                className="w-full rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-1)] px-2.5 py-1.5 font-mono text-xs"
              />
            </div>

            <div className="space-y-1">
              <label
                htmlFor="wf-template-id"
                className="block text-xs font-medium text-[var(--text-secondary)]"
              >
                Target Template
              </label>
              {templates.length > 0 ? (
                <select
                  id="wf-template-id"
                  value={templateId}
                  onChange={(e) => setTemplateId(e.target.value)}
                  className="w-full rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-1)] px-2.5 py-1.5 font-mono text-xs"
                >
                  {templates.map((t) => (
                    <option key={t.id} value={t.id}>
                      {t.name} ({t.slug})
                    </option>
                  ))}
                </select>
              ) : (
                <input
                  id="wf-template-id"
                  type="text"
                  required
                  value={templateId}
                  onChange={(e) => setTemplateId(e.target.value)}
                  className="w-full rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-1)] px-2.5 py-1.5 font-mono text-xs"
                />
              )}
            </div>

            <div className="space-y-1">
              <label
                htmlFor="wf-pool-id"
                className="block text-xs font-medium text-[var(--text-secondary)]"
              >
                Target Printer Pool
              </label>
              {pools.length > 0 ? (
                <select
                  id="wf-pool-id"
                  value={poolId}
                  onChange={(e) => setPoolId(e.target.value)}
                  className="w-full rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-1)] px-2.5 py-1.5 font-mono text-xs"
                >
                  {pools.map((p) => (
                    <option key={p.pool.id} value={p.pool.id}>
                      {p.pool.name} ({p.pool.id})
                    </option>
                  ))}
                </select>
              ) : (
                <input
                  id="wf-pool-id"
                  type="text"
                  required
                  value={poolId}
                  onChange={(e) => setPoolId(e.target.value)}
                  className="w-full rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-1)] px-2.5 py-1.5 font-mono text-xs"
                />
              )}
            </div>
          </div>

          <label className="flex items-center gap-2 text-xs text-[var(--text-secondary)]">
            <input
              type="checkbox"
              checked={enabled}
              onChange={(e) => setEnabled(e.target.checked)}
            />
            Activate watcher immediately upon saving
          </label>

          {error && (
            <div
              role="alert"
              className="rounded-[var(--radius-control)] border border-[#EF4444]/40 bg-[#EF4444]/10 px-3 py-2 text-xs text-[var(--color-safety-red-text)]"
            >
              {error}
            </div>
          )}

          {successMsg && (
            <div
              role="status"
              className="rounded-[var(--radius-control)] border border-[#10B981]/40 bg-[#10B981]/10 px-3 py-2 text-xs text-[var(--color-optical-text)]"
            >
              {successMsg}
            </div>
          )}

          <Button type="submit" variant="primary" disabled={busy}>
            <Save className="h-4 w-4" />
            Save &amp; Activate Watched Folder Rule
          </Button>
        </form>
      </SurfaceCard>

      {/* Persisted rules list */}
      <SurfaceCard elevation={1} className="space-y-3 lg:col-span-5">
        <div className="flex items-center justify-between border-b border-[var(--border-subtle)] pb-3">
          <h3 className="flex items-center gap-2 text-sm font-semibold text-[var(--text-primary)]">
            <FolderSync className="h-4 w-4 text-[var(--color-thermal-orange-text)]" />
            Active Watched Folder Rules ({rules.length})
          </h3>
        </div>

        {rules.length === 0 ? (
          <p className="text-xs text-[var(--text-muted)]">
            No watched folder rules configured yet. Drop a sample file on the left to
            create your first rule.
          </p>
        ) : (
          <div className="space-y-2.5">
            {rules.map((rule) => (
              <SurfaceCard
                key={rule.id}
                elevation={2}
                data-testid={`wf-rule-${rule.id}`}
                className="space-y-2 p-3"
              >
                <div className="flex items-start justify-between gap-2">
                  <div>
                    <div className="flex items-center gap-2">
                      <span className="text-sm font-semibold text-[var(--text-primary)]">
                        {rule.name}
                      </span>
                      <Badge variant={rule.enabled ? "optical" : "neutral"}>
                        {rule.enabled ? "ACTIVE" : "PAUSED"}
                      </Badge>
                      <Badge variant="neutral">{rule.file_format}</Badge>
                    </div>
                    <div className="mt-0.5 font-mono text-xs text-[var(--text-muted)]">
                      {rule.directory_path}
                    </div>
                  </div>
                  <div className="flex items-center gap-1">
                    <Button
                      type="button"
                      size="sm"
                      variant="secondary"
                      onClick={() => void onToggleRule(rule)}
                    >
                      {rule.enabled ? "Pause" : "Enable"}
                    </Button>
                    <Button
                      type="button"
                      size="sm"
                      variant="ghost"
                      aria-label={`Delete rule ${rule.name}`}
                      onClick={() => void onDeleteRule(rule.id)}
                    >
                      <Trash2 className="h-3.5 w-3.5 text-[var(--color-safety-red-text)]" />
                    </Button>
                  </div>
                </div>
                <div className="font-mono text-xs text-[var(--text-secondary)]">
                  pool={rule.pool_id} · template={rule.template_id} ·{" "}
                  {Object.keys(rule.field_mapping.mappings).length} mapped field(s)
                </div>
              </SurfaceCard>
            ))}
          </div>
        )}
      </SurfaceCard>
    </div>
  );
}

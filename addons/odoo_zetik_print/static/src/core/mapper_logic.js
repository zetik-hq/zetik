/** @odoo-module **/
// Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
// License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

const SAFE_SEGMENT_RE = /^[a-z][a-z0-9_]*$/;
const SUPPORTED_DPI = [203, 300, 600];

const ROUTING_LEVEL_LABELS = {
    operator: "Level 1: Operator",
    operation: "Level 2: Operation / Workcenter",
    location: "Level 2: Stock Location",
    warehouse: "Level 3: Warehouse",
    rule_default: "Level 4: Rule Default",
};

/**
 * Validate and join ORM path segments into a dotted field path (`a.b.c`).
 * @param {string[]} segments
 * @returns {string}
 */
export function serializeFieldPath(segments) {
    if (!Array.isArray(segments)) {
        throw new Error("segments must be an array");
    }
    const cleaned = [];
    for (const raw of segments) {
        const seg = String(raw || "").trim();
        if (!seg) {
            continue;
        }
        if (!SAFE_SEGMENT_RE.test(seg)) {
            throw new Error(`Illegal field path segment: ${seg}`);
        }
        cleaned.push(seg);
    }
    return cleaned.join(".");
}

/**
 * Parse a dotted field path into validated segments.
 * @param {string} path
 * @returns {string[]}
 */
export function parseFieldPath(path) {
    const cleaned = String(path || "").trim();
    if (!cleaned) {
        return [];
    }
    const parts = cleaned.split(".");
    for (const part of parts) {
        if (!SAFE_SEGMENT_RE.test(part)) {
            throw new Error(`Illegal field path segment: ${part}`);
        }
    }
    return parts;
}

/**
 * Append a validated field segment to an existing dotted path.
 * @param {string} currentPath
 * @param {string} segment
 * @returns {string}
 */
export function appendPathSegment(currentPath, segment) {
    const existing = parseFieldPath(currentPath);
    return serializeFieldPath([...existing, segment]);
}

/**
 * Remove the last segment from a dotted field path.
 * @param {string} currentPath
 * @returns {string}
 */
export function popPathSegment(currentPath) {
    const existing = parseFieldPath(currentPath);
    if (existing.length === 0) {
        return "";
    }
    return existing.slice(0, -1).join(".");
}

/**
 * Merge synced template variable schema with saved `zetik.field.mapping` rows.
 * @param {Array<Object>} schemaVars
 * @param {Array<Object>} existingMappings
 * @returns {Array<Object>}
 */
export function mergeSchemaWithMappings(schemaVars = [], existingMappings = []) {
    const byVar = new Map();
    for (const row of existingMappings) {
        const name = String(row.variable_name || "").trim();
        if (name && !byVar.has(name)) {
            byVar.set(name, row);
        }
    }

    const merged = [];
    const seen = new Set();

    for (const varDef of schemaVars) {
        const name = String(varDef.name || "").trim();
        if (!name || seen.has(name)) {
            continue;
        }
        seen.add(name);
        const saved = byVar.get(name);
        const defaultFormatter = varDef.type === "date" ? "date_yymmdd" : "none";
        merged.push({
            variable_name: name,
            type: varDef.type || "string",
            required: Boolean(varDef.required),
            gs1_hint: varDef.gs1_hint || null,
            fromSchema: true,
            field_path: saved ? String(saved.field_path || "") : "",
            formatter: saved ? String(saved.formatter || "none") : defaultFormatter,
            prefix: saved ? String(saved.prefix || "") : "",
            suffix: saved ? String(saved.suffix || "") : "",
            static_fallback: saved ? String(saved.static_fallback || "") : "",
        });
    }

    for (const row of existingMappings) {
        const name = String(row.variable_name || "").trim();
        if (!name || seen.has(name)) {
            continue;
        }
        seen.add(name);
        merged.push({
            variable_name: name,
            type: "string",
            required: false,
            gs1_hint: null,
            fromSchema: false,
            field_path: String(row.field_path || ""),
            formatter: String(row.formatter || "none"),
            prefix: String(row.prefix || ""),
            suffix: String(row.suffix || ""),
            static_fallback: String(row.static_fallback || ""),
        });
    }

    return merged;
}

/**
 * Build normalized arguments for `zetik.print.rule.action_preview_for_record`.
 * @param {Object} params
 * @returns {Object}
 */
export function buildPreviewRpcPayload({
    recordId,
    dpi = 203,
    lineIndex = 0,
    granularity = "record",
    lineField = "",
    qtyField = "quantity",
    rows = [],
}) {
    const parsedDpi = Number(dpi);
    const effectiveDpi = SUPPORTED_DPI.includes(parsedDpi) ? parsedDpi : 203;
    const effectiveLineIndex = Math.max(0, Math.floor(Number(lineIndex) || 0));

    const mappingOverrides = [];
    for (const row of rows) {
        const varName = String(row.variable_name || "").trim();
        if (!varName) {
            continue;
        }
        mappingOverrides.push({
            variable_name: varName,
            field_path: String(row.field_path || "").trim(),
            formatter: String(row.formatter || "none").trim(),
            prefix: String(row.prefix || ""),
            suffix: String(row.suffix || ""),
            static_fallback: String(row.static_fallback || ""),
        });
    }

    return {
        record_id: Number(recordId),
        dpi: effectiveDpi,
        line_index: effectiveLineIndex,
        granularity_override: granularity || "record",
        line_field_override: String(lineField || ""),
        qty_field_override: String(qtyField || "quantity"),
        mapping_overrides: mappingOverrides,
    };
}

/**
 * Format the resolved Printer Pool routing cascade badge for UI display.
 * @param {Object|null} resolvedPool
 * @returns {Object}
 */
export function formatRoutingLevelBadge(resolvedPool) {
    if (!resolvedPool || resolvedPool.error) {
        return {
            poolName: "",
            levelLabel: "Unresolved",
            healthStatus: "unknown",
            badgeClass: "text-bg-danger",
            error: (resolvedPool && resolvedPool.error) || "No Printer Pool resolved",
        };
    }
    const health = String(resolvedPool.health_status || "unknown").toLowerCase();
    let badgeClass = "text-bg-secondary";
    if (health === "ready") {
        badgeClass = "text-bg-success";
    } else if (health === "degraded") {
        badgeClass = "text-bg-warning";
    } else if (health === "offline") {
        badgeClass = "text-bg-danger";
    }

    return {
        poolName: resolvedPool.name || resolvedPool.pool_id || "",
        levelLabel: ROUTING_LEVEL_LABELS[resolvedPool.level] || String(resolvedPool.level || ""),
        healthStatus: health,
        badgeClass,
        error: null,
    };
}

/**
 * Classify and sort GS1/INCO compliance diagnostics from `POST /api/v1/preview`.
 * @param {Array<Object>} diagnostics
 * @returns {{ errorCount: number, warningCount: number, items: Array<Object> }}
 */
export function classifyDiagnostics(diagnostics = []) {
    const severityOrder = { error: 0, warning: 1, info: 2 };
    let errorCount = 0;
    let warningCount = 0;

    const items = diagnostics.map((diag) => {
        const sev = String(diag.severity || "warning").toLowerCase();
        if (sev === "error") {
            errorCount += 1;
        } else if (sev === "warning") {
            warningCount += 1;
        }
        const alertClass =
            sev === "error"
                ? "alert-danger"
                : sev === "warning"
                  ? "alert-warning"
                  : "alert-info";
        return {
            category: String(diag.category || "AUDIT"),
            severity: sev,
            code: String(diag.code || ""),
            target: diag.target || null,
            message: String(diag.message || ""),
            alertClass,
        };
    });

    items.sort((a, b) => (severityOrder[a.severity] ?? 3) - (severityOrder[b.severity] ?? 3));
    return { errorCount, warningCount, items };
}

/**
 * The text to show for a failed server call. The message of an Odoo error is always "Odoo Server Error":
 * the reason is in its data.
 * @param {any} err
 * @returns {string}
 */
export function rpcErrorText(err) {
    return String((err && ((err.data && err.data.message) || err.message)) || err);
}

/**
 * Create a cancellable debounce wrapper for live thermal preview refreshes.
 * @param {Function} fn
 * @param {number} delayMs
 * @returns {Function & { cancel: Function }}
 */
export function createDebouncer(fn, delayMs = 250) {
    let timerId = null;

    function debounced(...args) {
        if (timerId !== null) {
            clearTimeout(timerId);
        }
        timerId = setTimeout(() => {
            timerId = null;
            fn(...args);
        }, delayMs);
    }

    debounced.cancel = () => {
        if (timerId !== null) {
            clearTimeout(timerId);
            timerId = null;
        }
    };

    return debounced;
}

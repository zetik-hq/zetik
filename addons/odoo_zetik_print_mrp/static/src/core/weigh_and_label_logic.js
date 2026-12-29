/** @odoo-module **/
// Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
// License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

/**
 * Pure-JS shop-floor helpers for "Weigh & Label via Zetik" (zero Odoo/DOM imports).
 */

/**
 * Format exact integer milligrams as a 3-decimal kilogram string using BigInt arithmetic
 * (zero binary floating-point rounding drift).
 *
 * @param {number|bigint} weightMg
 * @returns {string}
 */
export function formatMgAsKg(weightMg) {
    const mg = typeof weightMg === "bigint" ? weightMg : BigInt(Math.trunc(Number(weightMg) || 0));
    const safeMg = mg < 0n ? 0n : mg;
    // Round half-up to grams (1 g = 1000 mg) so kg has 3 exact decimals.
    const grams = (safeMg + 500n) / 1000n;
    const wholeKg = grams / 1000n;
    const remGrams = grams % 1000n;
    return `${wholeKg}.${remGrams.toString().padStart(3, "0")}`;
}

/**
 * Build kwargs for `mrp.workorder.action_zetik_weigh_and_label`.
 *
 * @param {object} options
 * @returns {object}
 */
export function buildWeighAndLabelRpcPayload(options = {}) {
    const manualWeight =
        options.manualWeight !== undefined && options.manualWeight !== null && String(options.manualWeight).trim() !== ""
            ? String(options.manualWeight).trim()
            : null;
    const lotName =
        options.lotName !== undefined && options.lotName !== null && String(options.lotName).trim() !== ""
            ? String(options.lotName).trim()
            : null;
    const allergens =
        options.allergens !== undefined && options.allergens !== null && String(options.allergens).trim() !== ""
            ? String(options.allergens).trim()
            : null;
    const shelfLifeDays =
        options.shelfLifeDays !== undefined && options.shelfLifeDays !== null && options.shelfLifeDays !== ""
            ? Number(options.shelfLifeDays)
            : null;
    return {
        manual_weight: manualWeight,
        // The panel asks for kilograms. Without a unit, the server reads the unit of the work order.
        weight_uom: manualWeight === null ? null : "kg",
        lot_name: lotName,
        allergens,
        shelf_life_days: Number.isFinite(shelfLifeDays) ? shelfLifeDays : null,
        use_theoretical: Boolean(options.useTheoretical),
    };
}

/**
 * Update a failed `action_zetik_weigh_and_label` response with the outcome of the print over the LAN.
 *
 * @param {object} result
 * @param {{ok: boolean, rpcResult?: object, error?: string}} [outcome]
 * @returns {object}
 */
export function applyLanOutcome(result, outcome) {
    if (outcome && outcome.ok) {
        return { ...result, ok: true, error: false };
    }
    if (outcome && outcome.rpcResult) {
        // Zetik Edge already had this job: the error of the relay no longer says what to do.
        return { ...result, error: outcome.error };
    }
    return result;
}

/**
 * Format inline tablet feedback from `action_zetik_weigh_and_label` response.
 *
 * @param {object} result
 * @returns {{severity: string, message: string, canRetry: boolean, retryJobId: number|null}}
 */
export function formatShopFloorFeedback(result = {}) {
    if (!result.ok) {
        return {
            severity: "danger",
            message: result.error || "Zetik print failed. Tap Retry to resend safely.",
            canRetry: Boolean(result.retry_job_id),
            retryJobId: result.retry_job_id || null,
        };
    }

    const weightStr = result.weight_kg ? `${result.weight_kg} kg` : "confirmed weight";
    const sourceLabel = result.weight_source || "scale";
    const poolLabel = result.pool_name || "Zetik pool";
    const lotPart = result.lot_name ? ` (Lot ${result.lot_name})` : "";

    if (result.has_failover) {
        return {
            severity: "warning",
            message: `Auto-failover on ${poolLabel}: printed ${weightStr} [${sourceLabel}]${lotPart}.`,
            canRetry: false,
            retryJobId: null,
        };
    }

    return {
        severity: "success",
        message: `Printed ${weightStr} [${sourceLabel}]${lotPart} on ${poolLabel}.`,
        canRetry: false,
        retryJobId: null,
    };
}

/** @odoo-module **/
// Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
// License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

/**
 * Pure-JS dispatch and toast formatting helpers for Odoo Enterprise `stock_barcode`
 * handheld terminals (zero Odoo/DOM imports).
 */

/**
 * Build ORM RPC call parameters for `action_zetik_barcode_print`.
 *
 * @param {object} context
 * @returns {{model: string, method: string, args: Array, kwargs: object}|null}
 */
export function buildBarcodeRpcArgs(context = {}) {
    const model = context.resModel || "stock.picking";
    const resId = Number(context.resId);
    if (!Number.isInteger(resId) || resId <= 0) {
        return null;
    }
    const lineId = Number(context.activeLineId);
    const packageId = Number(context.activePackageId);
    const scannedBarcode =
        context.scannedBarcode !== undefined && context.scannedBarcode !== null
            ? String(context.scannedBarcode).trim()
            : "";

    return {
        model,
        method: "action_zetik_barcode_print",
        args: [[resId]],
        kwargs: {
            line_id: Number.isInteger(lineId) && lineId > 0 ? lineId : null,
            package_id: Number.isInteger(packageId) && packageId > 0 ? packageId : null,
            scanned_barcode: scannedBarcode || null,
        },
    };
}

/**
 * Format a compact handheld scanner toast descriptor from the server dispatch response.
 *
 * @param {object} result
 * @returns {{type: string, title: string, message: string, sticky: boolean, canRetry: boolean, retryJobId: number|null}}
 */
export function formatHandheldToast(result = {}) {
    const ok = Boolean(result.ok);
    const severity = result.severity || (ok ? (result.has_failover ? "warning" : "success") : "danger");
    return {
        type: severity,
        title: result.title || (ok ? "Zetik Printed" : "Zetik Print Failed"),
        message: result.message || result.error || (ok ? "Label printed." : "Zetik print failed."),
        sticky: severity === "danger",
        canRetry: Boolean(!ok && (result.can_retry || result.retry_job_id)),
        retryJobId: result.retry_job_id || null,
    };
}

/**
 * Execute a non-blocking handheld Zetik print with zero page reload, zero PDF popup,
 * and automatic browser-side LAN fallback when Cloud Relay returns 502/504/timeout.
 *
 * @param {object} params
 * @param {object} params.context
 * @param {Function} params.rpcCall
 * @param {Function} [params.lanFallback]
 * @returns {Promise<{ok: boolean, result: object|null, toast: object}>}
 */
export async function executeBarcodePrint({ context, rpcCall, lanFallback = null }) {
    const req = buildBarcodeRpcArgs(context);
    if (!req) {
        const toast = formatHandheldToast({
            ok: false,
            severity: "warning",
            title: "Zetik Print",
            message: "No active transfer selected on the barcode screen.",
        });
        return { ok: false, result: null, toast };
    }

    try {
        const res = (await rpcCall(req.model, req.method, req.args, req.kwargs)) || {};
        if (!res.ok && res.lan_fallback_eligible && res.job_id && typeof lanFallback === "function") {
            const outcomes = await lanFallback([res.job_id]);
            const first = Array.isArray(outcomes) ? outcomes[0] : null;
            if (first && first.ok) {
                const count = (first.response && first.response.total_labels) || 1;
                const recovered = {
                    ...res,
                    ok: true,
                    severity: "success",
                    title: "Zetik Printed (LAN)",
                    message: `Relay unreachable — printed ${count} label(s) directly over LAN to ${res.pool_name || "Edge Node"}.`,
                    can_retry: false,
                    retry_job_id: false,
                };
                return { ok: true, result: recovered, toast: formatHandheldToast(recovered) };
            }
            if (first && first.rpcResult) {
                // Zetik Edge already had this job: the error of the relay no longer says what to do.
                const refused = { ...res, message: first.error };
                return { ok: false, result: refused, toast: formatHandheldToast(refused) };
            }
        }
        return {
            ok: Boolean(res.ok),
            result: res,
            toast: formatHandheldToast(res),
        };
    } catch (err) {
        const errMsg = (err && err.message) || String(err);
        const failed = {
            ok: false,
            severity: "danger",
            title: "Zetik Print Failed",
            message: `Network error: ${errMsg}`,
            can_retry: false,
            retry_job_id: null,
        };
        return { ok: false, result: failed, toast: formatHandheldToast(failed) };
    }
}

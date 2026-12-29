/** @odoo-module **/
// Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
// License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

const FALLBACK_STATUS_CODES = new Set([502, 503, 504]);

/**
 * Determine whether a Cloud Relay print failure should automatically fall back to direct LAN dispatch.
 * @param {Object} params
 * @returns {boolean}
 */
export function shouldTriggerLanFallback({
    connectionMode,
    edgeUrl,
    statusCode = null,
    isTimeout = false,
    isTransportError = false,
} = {}) {
    if (connectionMode !== "cloud_relay") {
        return false;
    }
    const cleanedUrl = String(edgeUrl || "").trim();
    if (!/^https?:\/\/[^/\s]+/i.test(cleanedUrl)) {
        return false;
    }
    if (isTimeout || isTransportError) {
        return true;
    }
    if (statusCode !== null && statusCode !== undefined && FALLBACK_STATUS_CODES.has(Number(statusCode))) {
        return true;
    }
    return false;
}

/**
 * Build the Fetch API arguments for direct LAN dispatch to `zetik-edge`.
 * @param {Object} descriptor
 * @returns {{ url: string, init: RequestInit }}
 */
export function buildDirectLanRequest(descriptor) {
    if (!descriptor || !descriptor.url || !descriptor.body) {
        throw new Error("Invalid LAN fallback descriptor: url and body are required");
    }
    const headers = {
        Accept: "application/json",
        "Content-Type": "application/json",
        ...(descriptor.headers || {}),
    };
    return {
        url: String(descriptor.url),
        init: {
            method: "POST",
            mode: "cors",
            headers,
            body: JSON.stringify(descriptor.body),
        },
    };
}

/**
 * Execute direct LAN dispatch from the browser and report the result back to Odoo via RPC.
 * @param {Object} params
 * @param {Object} params.descriptor
 * @param {Function} [params.fetchImpl]
 * @param {Function} params.reportResult
 * @param {number} [params.timeoutMs]
 * @returns {Promise<{ ok: boolean, fallbackUsed: boolean, response?: Object, rpcResult?: Object, error?: string }>}
 */
export async function executeLanFallback({
    descriptor,
    fetchImpl = globalThis.fetch,
    reportResult,
    timeoutMs = 5000,
}) {
    if (!descriptor || !descriptor.job_id) {
        return { ok: false, fallbackUsed: false, error: "Missing LAN fallback descriptor" };
    }

    const { url, init } = buildDirectLanRequest(descriptor);
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), timeoutMs);

    try {
        const res = await fetchImpl(url, { ...init, signal: controller.signal });
        let payload = {};
        try {
            payload = await res.json();
        } catch {
            payload = {};
        }

        if (!res.ok) {
            const detail = (payload && payload.error) || `HTTP ${res.status}`;
            return {
                ok: false,
                fallbackUsed: true,
                error: `Direct LAN fallback failed (${detail})`,
            };
        }

        const rpcResult = reportResult
            ? await reportResult(descriptor.job_id, payload)
            : null;
        if (rpcResult && rpcResult.status === "failed") {
            // Zetik Edge already had this job, and did not print it.
            return {
                ok: false,
                fallbackUsed: true,
                response: payload,
                rpcResult,
                error: rpcResult.error || "Zetik Edge did not print this job",
            };
        }
        return {
            ok: true,
            fallbackUsed: true,
            response: payload,
            rpcResult,
        };
    } catch (err) {
        const message = err && err.name === "AbortError"
            ? `Direct LAN fallback timed out after ${timeoutMs} ms`
            : String((err && err.message) || err);
        return {
            ok: false,
            fallbackUsed: true,
            error: message,
        };
    } finally {
        clearTimeout(timer);
    }
}

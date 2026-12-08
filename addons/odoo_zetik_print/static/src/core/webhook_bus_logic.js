/** @odoo-module **/
// Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
// License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

export const ZETIK_BUS_NOTIFICATION_TYPE = "zetik_edge_event";

const ALLOWED_TYPES = new Set(["info", "success", "warning", "danger"]);

/**
 * Normalize an incoming `bus.bus` `zetik_edge_event` payload into an Odoo notification spec.
 * Returns `null` when the payload is empty or invalid.
 */
export function formatEdgeBusNotification(payload) {
    if (!payload || typeof payload !== "object") {
        return null;
    }
    const message = typeof payload.message === "string" ? payload.message.trim() : "";
    if (!message) {
        return null;
    }
    const rawSeverity = typeof payload.severity === "string" ? payload.severity.trim() : "info";
    const type = ALLOWED_TYPES.has(rawSeverity) ? rawSeverity : "info";
    const title = typeof payload.title === "string" && payload.title.trim()
        ? payload.title.trim()
        : "Zetik Edge";
    const sticky = type === "danger";

    return {
        title,
        message,
        type,
        sticky,
        eventType: payload.event_type || "",
        poolId: payload.pool_id || "",
        jobId: payload.job_id || "",
    };
}

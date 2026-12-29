/** @odoo-module **/
// Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
// License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import { registry } from "@web/core/registry";
import { executeLanFallback } from "../core/lan_fallback_logic";

/**
 * OWL service and client action for automatic client-side LAN browser fallback
 * when Cloud Relay dispatch fails with HTTP 502/503/504 or a timeout.
 */
export const zetikLanPrintService = {
    dependencies: ["orm", "notification"],

    start(env, { orm, notification }) {
        async function dispatchFallbackForJobs(jobIds = []) {
            const ids = Array.isArray(jobIds) ? jobIds : [jobIds];
            const outcomes = [];

            for (const jobId of ids) {
                if (!jobId) {
                    continue;
                }
                const descriptor = await orm.call(
                    "zetik.print.job",
                    "action_get_lan_fallback_descriptor",
                    [[jobId]],
                );
                if (!descriptor) {
                    continue;
                }

                const outcome = await executeLanFallback({
                    descriptor,
                    reportResult: async (id, responsePayload) =>
                        orm.call(
                            "zetik.print.job",
                            "action_report_lan_fallback_result",
                            [[id], responsePayload],
                        ),
                    timeoutMs: 5000,
                });
                outcomes.push({ jobId, ...outcome });

                if (outcome.ok) {
                    const labelCount = (outcome.response && outcome.response.total_labels) || 1;
                    notification.add(
                        `Cloud relay unreachable — printed ${labelCount} label(s) directly over LAN to ${descriptor.pool_name || descriptor.url}.`,
                        { type: "success" },
                    );
                } else {
                    notification.add(
                        `Direct LAN fallback failed for job #${jobId}: ${outcome.error}`,
                        { type: "danger", sticky: true },
                    );
                }
            }
            return outcomes;
        }

        return {
            dispatchFallbackForJobs,
        };
    },
};

registry.category("services").add("zetik_lan_print", zetikLanPrintService);

registry.category("actions").add("zetik_lan_fallback_dispatch", async (env, action) => {
    const params = (action && action.params) || {};
    const jobIds = params.job_ids || [];
    const service = env.services.zetik_lan_print;
    if (service && jobIds.length > 0) {
        await service.dispatchFallbackForJobs(jobIds);
    }
    // Odoo runs the action that a client action returns.
    return params.next;
});

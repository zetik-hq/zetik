/** @odoo-module **/
// Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
// License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import { Component, useState } from "@odoo/owl";
import { registry } from "@web/core/registry";
import { useService } from "@web/core/utils/hooks";
import { viewWidgetEntry } from "@odoo_zetik_print/core/odoo_version_adapter";

import {
    buildWeighAndLabelRpcPayload,
    formatMgAsKg,
    formatShopFloorFeedback,
} from "../../core/weigh_and_label_logic";

/**
 * Touch-friendly Shop Floor widget for "Weigh & Label via Zetik" on `mrp.workorder`.
 * Reads stabilized scale weight (or falls back to manual/theoretical weight), updates
 * produced quantity & lot, and dispatches finished-goods labels with inline error/retry.
 */
export class ZetikWeighAndLabelWidget extends Component {
    static template = "odoo_zetik_print_mrp.WeighAndLabelWidget";
    static props = {
        record: { type: Object, optional: true },
        readonly: { type: Boolean, optional: true },
    };

    setup() {
        this.orm = useService("orm");
        this.notification = useService("notification");
        this.state = useState({
            busy: false,
            scaleReading: null,
            manualWeight: "",
            lotName: "",
            feedback: null,
        });
    }

    get workorderId() {
        return this.props.record && this.props.record.resId;
    }

    get scaleId() {
        return (this.props.record && this.props.record.data && this.props.record.data.zetik_scale_id) || "";
    }

    async onReadScale() {
        if (!this.workorderId || this.state.busy) {
            return;
        }
        this.state.busy = true;
        try {
            const res = await this.orm.call(
                "mrp.workorder",
                "action_zetik_read_scale",
                [[this.workorderId]],
            );
            if (res && res.ok) {
                this.state.scaleReading = {
                    weightKg: res.weight_kg || formatMgAsKg(res.weight_mg),
                    stable: Boolean(res.stable),
                    scaleId: res.scale_id,
                };
                this.state.feedback = null;
            } else {
                this.state.feedback = {
                    severity: "warning",
                    message: (res && res.error) || "Scale unavailable — enter manual weight or use theoretical weight.",
                    canRetry: false,
                    retryJobId: null,
                };
            }
        } catch (err) {
            this.state.feedback = {
                severity: "warning",
                message: `Scale read error: ${(err && err.message) || err}. You may enter a manual weight.`,
                canRetry: false,
                retryJobId: null,
            };
        } finally {
            this.state.busy = false;
        }
    }

    async onWeighAndLabel(useTheoretical = false) {
        if (!this.workorderId || this.state.busy) {
            return;
        }
        this.state.busy = true;
        try {
            const kwargs = buildWeighAndLabelRpcPayload({
                manualWeight: this.state.manualWeight,
                lotName: this.state.lotName,
                useTheoretical,
            });
            const res = await this.orm.call(
                "mrp.workorder",
                "action_zetik_weigh_and_label",
                [[this.workorderId]],
                kwargs,
            );
            if (res && !res.ok && res.lan_fallback_eligible && res.job_id) {
                const lanService = this.env.services && this.env.services.zetik_lan_print;
                if (lanService) {
                    const outcomes = await lanService.dispatchFallbackForJobs([res.job_id]);
                    if (outcomes && outcomes[0] && outcomes[0].ok) {
                        res.ok = true;
                        res.error = false;
                    }
                }
            }
            const feedback = formatShopFloorFeedback(res || {});
            this.state.feedback = feedback;
            this.notification.add(feedback.message, {
                type: feedback.severity,
                sticky: feedback.severity === "danger",
            });
        } catch (err) {
            this.state.feedback = {
                severity: "danger",
                message: `Weigh & Label failed: ${(err && err.message) || err}`,
                canRetry: false,
                retryJobId: null,
            };
        } finally {
            this.state.busy = false;
        }
    }

    async onRetryJob() {
        const retryId = this.state.feedback && this.state.feedback.retryJobId;
        if (!this.workorderId || !retryId || this.state.busy) {
            return;
        }
        this.state.busy = true;
        try {
            const res = await this.orm.call(
                "mrp.workorder",
                "action_zetik_retry_job",
                [[this.workorderId], retryId],
            );
            const feedback = formatShopFloorFeedback(res || {});
            this.state.feedback = feedback;
            this.notification.add(feedback.message, {
                type: feedback.severity,
                sticky: feedback.severity === "danger",
            });
        } catch (err) {
            this.state.feedback = {
                severity: "danger",
                message: `Retry failed: ${(err && err.message) || err}`,
                canRetry: true,
                retryJobId: retryId,
            };
        } finally {
            this.state.busy = false;
        }
    }
}

registry.category("view_widgets").add("zetik_weigh_and_label", viewWidgetEntry(ZetikWeighAndLabelWidget));

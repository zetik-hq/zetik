/** @odoo-module **/
// Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
// License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import { useState } from "@odoo/owl";
import { patch } from "@web/core/utils/patch";
import { useService } from "@web/core/utils/hooks";
import MainComponent from "@stock_barcode/components/main";

import { executeBarcodePrint, formatHandheldToast } from "../core/barcode_print_logic";

/**
 * Patch Odoo Enterprise `stock_barcode` MainComponent with a glove-friendly
 * native Zetik print button and inline retry feedback (zero page reload / zero PDF tab).
 */
patch(MainComponent.prototype, {
    setup() {
        super.setup(...arguments);
        this.zetikOrm = useService("orm");
        this.zetikNotification = useService("notification");
        this.zetikState = useState({
            busy: false,
            lastRetryJobId: null,
            lastError: "",
        });
    },

    _zetikBarcodeContext() {
        const resModel = (this.props && this.props.model) || (this.env.model && this.env.model.resModel) || "stock.picking";
        const resId =
            (this.props && this.props.resId) ||
            (this.env.model && this.env.model.resId) ||
            (this.env.model && this.env.model.record && this.env.model.record.id) ||
            null;
        const selectedLine = this.env.model && this.env.model.selectedLine;
        const activeLineId = selectedLine && selectedLine.id ? selectedLine.id : null;
        const activePackageId =
            selectedLine && selectedLine.result_package_id
                ? selectedLine.result_package_id.id || selectedLine.result_package_id
                : null;
        const scannedBarcode = (this.env.model && this.env.model.lastScannedBarcode) || "";
        return {
            resModel,
            resId,
            activeLineId,
            activePackageId,
            scannedBarcode,
        };
    },

    async onZetikBarcodePrint() {
        if (this.zetikState.busy) {
            return;
        }
        this.zetikState.busy = true;
        try {
            const lanService = this.env.services && this.env.services.zetik_lan_print;
            const outcome = await executeBarcodePrint({
                context: this._zetikBarcodeContext(),
                rpcCall: (model, method, args, kwargs) =>
                    this.zetikOrm.call(model, method, args, kwargs),
                lanFallback: lanService
                    ? (jobIds) => lanService.dispatchFallbackForJobs(jobIds)
                    : null,
            });
            const toast = outcome.toast;
            this.zetikState.lastRetryJobId = toast.canRetry ? toast.retryJobId : null;
            this.zetikState.lastError = outcome.ok ? "" : toast.message;
            this.zetikNotification.add(toast.message, {
                title: toast.title,
                type: toast.type,
                sticky: toast.sticky,
            });
        } finally {
            this.zetikState.busy = false;
        }
    },

    async onZetikBarcodeRetry() {
        const retryId = this.zetikState.lastRetryJobId;
        const ctx = this._zetikBarcodeContext();
        if (!retryId || !ctx.resId || this.zetikState.busy) {
            return;
        }
        this.zetikState.busy = true;
        try {
            const res = await this.zetikOrm.call(
                ctx.resModel,
                "action_zetik_barcode_retry",
                [[ctx.resId], retryId],
            );
            const toast = formatHandheldToast(res || {});
            this.zetikState.lastRetryJobId = toast.canRetry ? toast.retryJobId : null;
            this.zetikState.lastError = res && res.ok ? "" : toast.message;
            this.zetikNotification.add(toast.message, {
                title: toast.title,
                type: toast.type,
                sticky: toast.sticky,
            });
        } catch (err) {
            this.zetikNotification.add(`Retry failed: ${(err && err.message) || err}`, {
                title: "Zetik Print Failed",
                type: "danger",
                sticky: true,
            });
        } finally {
            this.zetikState.busy = false;
        }
    },
});

// Part of Zetik Print Connector for ERPNext (Frappe). See LICENSE file for details.
// SPDX-License-Identifier: GPL-3.0-or-later

export const SUPPORTED_DOCTYPES = Object.freeze([
    "Delivery Note",
    "Stock Entry",
    "Purchase Receipt",
    "Work Order",
    "Batch",
    "Serial No",
    "Item",
]);

export const PRINT_METHOD = "erpnext_zetik_print.api.print_document";

export function isSupportedDocType(doctype) {
    return typeof doctype === "string" && SUPPORTED_DOCTYPES.includes(doctype);
}

export function buildPrintRpcArgs({
    doctype,
    docname,
    poolId = null,
    templateCommitId = null,
    reprintReason = null,
    seq = 1,
}) {
    if (!isSupportedDocType(doctype)) {
        throw new Error(`Unsupported DocType for Zetik Print: ${doctype}`);
    }
    const trimmedName = typeof docname === "string" ? docname.trim() : "";
    if (!trimmedName) {
        throw new Error("docname must be a non-empty string");
    }
    const args = {
        doctype,
        docname: trimmedName,
        seq: Number.isInteger(seq) && seq > 0 ? seq : 1,
    };
    if (poolId && String(poolId).trim()) {
        args.pool_id = String(poolId).trim();
    }
    if (templateCommitId && String(templateCommitId).trim()) {
        args.template_commit_id = String(templateCommitId).trim();
    }
    if (reprintReason && String(reprintReason).trim()) {
        args.reprint_reason = String(reprintReason).trim();
    }
    return args;
}

export function formatPrintFeedback(result) {
    if (!result || typeof result !== "object") {
        return {
            indicator: "red",
            message: "Zetik Edge returned an empty print response.",
        };
    }
    if (result.status === "SKIPPED") {
        return {
            indicator: "orange",
            message: "No printable label rows found for this document.",
        };
    }
    const labels = Number(result.total_labels || 0);
    const jobId = result.job_id || "unknown";
    if (result.deduplicated) {
        return {
            indicator: "blue",
            message: `Label job ${jobId} was already printed (deduplicated, ${labels} label(s)).`,
        };
    }
    return {
        indicator: "green",
        message: `Printed ${labels} label(s) via Zetik Edge (job ${jobId}).`,
    };
}

export function registerFormPrintButton(frm, frappeApi) {
    if (!frm || !frm.doc || frm.doc.__islocal) {
        return false;
    }
    if (!isSupportedDocType(frm.doctype)) {
        return false;
    }
    const translate = typeof frappeApi?.__ === "function" ? frappeApi.__ : (s) => s;
    frm.add_custom_button(translate("Print Label"), () => {
        const args = buildPrintRpcArgs({
            doctype: frm.doctype,
            docname: frm.doc.name,
        });
        frappeApi.call({
            method: PRINT_METHOD,
            args,
            freeze: true,
            freeze_message: translate("Sending label to Zetik Edge..."),
            callback(r) {
                if (r && r.message) {
                    const feedback = formatPrintFeedback(r.message);
                    frappeApi.show_alert({
                        message: feedback.message,
                        indicator: feedback.indicator,
                    });
                }
            },
        });
    });
    return true;
}

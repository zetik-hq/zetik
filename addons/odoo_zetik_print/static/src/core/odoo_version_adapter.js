/** @odoo-module **/
/* Part of Zetik Print Connector for Odoo. License LGPL-3.0 or later. */

/**
 * Target Odoo major version stamped by `scripts/package-odoo-addons.py`.
 * Defaults to 18 in the canonical source tree.
 */
export const ODOO_TARGET_MAJOR = 18;

/**
 * Canonical list view type for the target Odoo major version ("tree" for v16-v17, "list" for v18-v19).
 */
export const LIST_VIEW_TYPE = "list";

/**
 * Build an Odoo `ir.actions.act_window` view_mode string compatible with the target Odoo version.
 *
 * @param {boolean} includeForm
 * @returns {string}
 */
export function buildListFormViewMode(includeForm = true) {
    return includeForm ? `${LIST_VIEW_TYPE},form` : LIST_VIEW_TYPE;
}

/**
 * Build the `view_widgets` registry entry of a component.
 * Odoo 16 expects the component class, and Odoo 17 introduced an object that describes it.
 */
export function viewWidgetEntry(component, major = ODOO_TARGET_MAJOR) {
    return major < 17 ? component : { component };
}

/**
 * Call `callback` with the payload of each bus notification of the given type.
 * Odoo 17 introduced `bus_service.subscribe`. Odoo 16 hands over all the notifications together.
 */
export function subscribeToBus(busService, type, callback, major = ODOO_TARGET_MAJOR) {
    if (major >= 17) {
        busService.subscribe(type, callback);
        return;
    }
    busService.addEventListener("notification", ({ detail: notifications }) => {
        for (const notification of notifications) {
            if (notification.type === type) {
                callback(notification.payload);
            }
        }
    });
    busService.start();
}

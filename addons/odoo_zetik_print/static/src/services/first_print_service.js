/** @odoo-module **/
// Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
// License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import { registry } from "@web/core/registry";
import { FIRST_PRINT_NOTIFICATION_TYPE, firstPrintNotification } from "../core/first_print_logic";
import { subscribeToBus } from "../core/odoo_version_adapter";

/** Shows the one-time message that Odoo sends to the user of the first completed print. */
export const zetikFirstPrintService = {
    dependencies: ["bus_service", "notification"],

    start(env, { bus_service, notification }) {
        subscribeToBus(bus_service, FIRST_PRINT_NOTIFICATION_TYPE, () => {
            const { message, options } = firstPrintNotification((...args) => window.open(...args));
            notification.add(message, options);
        });
    },
};

registry.category("services").add("zetik_first_print", zetikFirstPrintService);

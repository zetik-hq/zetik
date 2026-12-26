/** @odoo-module **/
// Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
// License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import { registry } from "@web/core/registry";
import { subscribeToBus } from "../core/odoo_version_adapter";
import {
    ZETIK_BUS_NOTIFICATION_TYPE,
    formatEdgeBusNotification,
} from "../core/webhook_bus_logic";

/**
 * OWL service subscribing to `bus.bus` `zetik_edge_event` notifications
 * pushed by `/zetik/webhook/event` when printers fault, failover, or complete jobs.
 */
export const zetikWebhookBusService = {
    dependencies: ["bus_service", "notification"],

    start(env, { bus_service, notification }) {
        subscribeToBus(bus_service, ZETIK_BUS_NOTIFICATION_TYPE, (payload) => {
            const toast = formatEdgeBusNotification(payload);
            if (!toast) {
                return;
            }
            notification.add(toast.message, {
                title: toast.title,
                type: toast.type,
                sticky: toast.sticky,
            });
        });
    },
};

registry.category("services").add("zetik_webhook_bus", zetikWebhookBusService);

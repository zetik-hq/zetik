// Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
// License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import test from "node:test";
import assert from "node:assert/strict";

import {
    ZETIK_BUS_NOTIFICATION_TYPE,
    formatEdgeBusNotification,
} from "../static/src/core/webhook_bus_logic.js";

test("formatEdgeBusNotification maps printer_faulted to sticky danger toast", () => {
    const toast = formatEdgeBusNotification({
        type: ZETIK_BUS_NOTIFICATION_TYPE,
        event_type: "printer_faulted",
        severity: "danger",
        title: "Printer Fault (Dock A)",
        message: "Printer zebra-1 faulted on Dock A: Ribbon out",
    });
    assert.equal(toast.type, "danger");
    assert.equal(toast.sticky, true);
    assert.equal(toast.title, "Printer Fault (Dock A)");
    assert.match(toast.message, /Ribbon out/);
});

test("formatEdgeBusNotification maps failover_triggered and wear_alert to warning toast", () => {
    const toast = formatEdgeBusNotification({
        type: ZETIK_BUS_NOTIFICATION_TYPE,
        event_type: "failover_triggered",
        severity: "warning",
        title: "Auto-Failover (Dock A)",
        message: "Pool Dock A failed over from zebra-1 to zebra-2",
    });
    assert.equal(toast.type, "warning");
    assert.equal(toast.sticky, false);
    assert.match(toast.message, /zebra-2/);
});

test("formatEdgeBusNotification ignores invalid or empty payloads", () => {
    assert.equal(formatEdgeBusNotification(null), null);
    assert.equal(formatEdgeBusNotification({}), null);
});

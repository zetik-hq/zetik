import test from "node:test";
import assert from "node:assert/strict";

import {
    ODOO_TARGET_MAJOR,
    LIST_VIEW_TYPE,
    buildListFormViewMode,
    subscribeToBus,
    viewWidgetEntry,
} from "../static/src/core/odoo_version_adapter.js";

test("odoo_version_adapter exposes canonical Odoo 18 defaults", () => {
    assert.equal(ODOO_TARGET_MAJOR, 18);
    assert.equal(LIST_VIEW_TYPE, "list");
    assert.equal(buildListFormViewMode(true), "list,form");
    assert.equal(buildListFormViewMode(false), "list");
});

test("a view widget is registered as its class on Odoo 16, and as a description since Odoo 17", () => {
    class Widget {}
    assert.equal(viewWidgetEntry(Widget, 16), Widget);
    assert.deepEqual(viewWidgetEntry(Widget, 17), { component: Widget });
    assert.deepEqual(viewWidgetEntry(Widget), { component: Widget });
});

test("the bus of Odoo 16 hands over every notification, and only the asked type gets through", () => {
    // Odoo 16's bus service has no `subscribe` method.
    const bus = new EventTarget();
    let started = 0;
    const busService = {
        addEventListener: bus.addEventListener.bind(bus),
        start: () => {
            started += 1;
        },
    };
    const received = [];
    subscribeToBus(busService, "zetik_edge_event", (payload) => received.push(payload), 16);

    const notifications = new Event("notification");
    notifications.detail = [
        { type: "mail.record/insert", payload: { message: "other" } },
        { type: "zetik_edge_event", payload: { message: "Printer offline" } },
    ];
    bus.dispatchEvent(notifications);

    assert.deepEqual(received, [{ message: "Printer offline" }]);
    assert.equal(started, 1);
});

test("the bus since Odoo 17 is asked for the type", () => {
    const subscriptions = [];
    const busService = { subscribe: (type, callback) => subscriptions.push([type, callback]) };
    const callback = () => {};
    subscribeToBus(busService, "zetik_edge_event", callback);
    assert.deepEqual(subscriptions, [["zetik_edge_event", callback]]);
});

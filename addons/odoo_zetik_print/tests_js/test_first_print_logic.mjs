// Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
// License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import test from "node:test";
import assert from "node:assert/strict";

import { firstPrintNotification } from "../static/src/core/first_print_logic.js";

test("the message of the first print stays open and gives the email address", () => {
    const { message, options } = firstPrintNotification(() => {});
    assert.match(message, /oss@zetik\.io/);
    assert.equal(options.sticky, true);
});

test("the Discussion opens only when the user asks for it", () => {
    const opened = [];
    const { options } = firstPrintNotification((...args) => opened.push(args));
    assert.deepEqual(opened, []);

    assert.equal(options.buttons.length, 1);
    options.buttons[0].onClick();
    assert.deepEqual(opened, [
        ["https://github.com/zetik-hq/zetik/discussions/1", "_blank", "noopener"],
    ]);
});

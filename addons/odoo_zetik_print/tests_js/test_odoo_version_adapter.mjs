import test from "node:test";
import assert from "node:assert/strict";

import {
    ODOO_TARGET_MAJOR,
    LIST_VIEW_TYPE,
    buildListFormViewMode,
} from "../static/src/core/odoo_version_adapter.js";

test("odoo_version_adapter exposes canonical Odoo 18 defaults", () => {
    assert.equal(ODOO_TARGET_MAJOR, 18);
    assert.equal(LIST_VIEW_TYPE, "list");
    assert.equal(buildListFormViewMode(true), "list,form");
    assert.equal(buildListFormViewMode(false), "list");
});

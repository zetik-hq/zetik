// Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
// License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import test from "node:test";
import assert from "node:assert/strict";

import {
    buildDirectLanRequest,
    executeLanFallback,
    shouldTriggerLanFallback,
} from "../static/src/core/lan_fallback_logic.js";

test("shouldTriggerLanFallback detects cloud_relay 502/timeout failures only", () => {
    assert.equal(
        shouldTriggerLanFallback({
            connectionMode: "cloud_relay",
            edgeUrl: "http://192.168.10.25:4175",
            statusCode: 502,
        }),
        true,
    );
    assert.equal(
        shouldTriggerLanFallback({
            connectionMode: "cloud_relay",
            edgeUrl: "http://192.168.10.25:4175",
            isTimeout: true,
        }),
        true,
    );
    assert.equal(
        shouldTriggerLanFallback({
            connectionMode: "lan",
            edgeUrl: "http://192.168.10.25:4175",
            statusCode: 502,
        }),
        false,
    );
    assert.equal(
        shouldTriggerLanFallback({
            connectionMode: "cloud_relay",
            edgeUrl: "http://192.168.10.25:4175",
            statusCode: 400,
        }),
        false,
    );
});

test("buildDirectLanRequest builds a POST fetch request with Idempotency-Key and Bearer token", () => {
    const req = buildDirectLanRequest({
        job_id: 77,
        url: "http://192.168.10.25:4175/api/v1/print",
        headers: {
            "Accept": "application/json",
            "Content-Type": "application/json",
            "Idempotency-Key": "odoo:prod:stock.picking:10:1:1",
            "Authorization": "Bearer ztk_abc",
        },
        body: {
            pool_id: "pool-pack-1",
            variables: { sscc: "337000000000000018" },
            format: "ZPL2",
            quantity: 1,
        },
    });
    assert.equal(req.url, "http://192.168.10.25:4175/api/v1/print");
    assert.equal(req.init.method, "POST");
    assert.equal(req.init.headers["Idempotency-Key"], "odoo:prod:stock.picking:10:1:1");
    assert.equal(req.init.headers["Authorization"], "Bearer ztk_abc");
    assert.equal(JSON.parse(req.init.body).pool_id, "pool-pack-1");
});

test("executeLanFallback posts directly to edge_url and reports success back to Odoo", async () => {
    const descriptor = {
        job_id: 77,
        url: "http://192.168.10.25:4175/api/v1/print",
        headers: {
            "Accept": "application/json",
            "Content-Type": "application/json",
            "Idempotency-Key": "odoo:prod:stock.picking:10:1:1",
            "Authorization": "Bearer ztk_abc",
        },
        body: { pool_id: "pool-pack-1", variables: { sku: "A1" }, format: "ZPL2", quantity: 1 },
    };

    const capturedFetch = [];
    const reported = [];

    const outcome = await executeLanFallback({
        descriptor,
        fetchImpl: async (url, init) => {
            capturedFetch.push({ url, init });
            return {
                ok: true,
                status: 200,
                json: async () => ({
                    job_id: "edge-job-99",
                    status: "COMPLETED",
                    total_labels: 1,
                    printed_by_printer: { "zebra-01": 1 },
                    failovers: [],
                    deduplicated: false,
                }),
            };
        },
        reportResult: async (jobId, responsePayload) => {
            reported.push({ jobId, responsePayload });
            return { status: "completed", job_id: jobId, updated: true };
        },
        timeoutMs: 2000,
    });

    assert.equal(outcome.ok, true);
    assert.equal(outcome.fallbackUsed, true);
    assert.equal(capturedFetch.length, 1);
    assert.equal(capturedFetch[0].url, "http://192.168.10.25:4175/api/v1/print");
    assert.equal(reported.length, 1);
    assert.equal(reported[0].jobId, 77);
    assert.equal(reported[0].responsePayload.job_id, "edge-job-99");
});

test("executeLanFallback reports an error when Odoo leaves the job failed", async () => {
    const outcome = await executeLanFallback({
        descriptor: {
            job_id: 79,
            url: "http://192.168.10.25:4175/api/v1/print",
            body: { pool_id: "pool-pack-1", variables: {}, format: "ZPL2", quantity: 1 },
        },
        fetchImpl: async () => ({
            ok: true,
            status: 200,
            json: async () => ({
                job_id: "edge-job-100",
                status: "FAILED",
                deduplicated: true,
                total_labels: 0,
                printed_by_printer: {},
                failovers: [],
            }),
        }),
        reportResult: async (jobId) => ({
            status: "failed",
            job_id: jobId,
            updated: true,
            error: "Printer is offline. Check whether a label came out.",
        }),
    });

    assert.equal(outcome.ok, false);
    assert.equal(outcome.fallbackUsed, true);
    assert.equal(outcome.error, "Printer is offline. Check whether a label came out.");
});

test("executeLanFallback returns structured error when direct LAN fetch fails", async () => {
    const descriptor = {
        job_id: 78,
        url: "http://192.168.10.25:4175/api/v1/print",
        headers: { "Idempotency-Key": "odoo:prod:stock.picking:10:1:2" },
        body: { pool_id: "pool-pack-1", variables: {}, format: "ZPL2", quantity: 1 },
    };
    let reportCalled = false;

    const outcome = await executeLanFallback({
        descriptor,
        fetchImpl: async () => {
            throw new Error("ECONNREFUSED");
        },
        reportResult: async () => {
            reportCalled = true;
        },
        timeoutMs: 1000,
    });

    assert.equal(outcome.ok, false);
    assert.equal(outcome.fallbackUsed, true);
    assert.match(outcome.error, /ECONNREFUSED/);
    assert.equal(reportCalled, false);
});

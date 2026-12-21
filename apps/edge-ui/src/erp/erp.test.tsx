import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import type {
  ErpBridgeStatus,
  ErpConnectorProfileRecord,
  ErpFieldMappingRecord,
  ErpStatusEvent,
  ErpSubscriptionStateRecord,
  ErpTestConnectionResult,
} from "../types.js";
import {
  ErpPanel,
  SAFETY_RED_HEX,
  buildInboundReceiverUrl,
  healthTone,
  validateErpProfileForm,
  type ErpPanelApi,
} from "./ErpPanel.js";

const INITIAL_STATUS: ErpBridgeStatus = {
  enabled: true,
  connectors: [
    {
      profile_id: "erp_sap_1",
      name: "SAP Plant 01",
      connector_kind: "SAP_IDOC",
      transport_mode: "IDOC_XML_HTTP",
      health: "CONNECTED",
      last_event_at: "2026-12-14T08:00:00Z",
      error_count: 0,
      last_error: null,
    },
    {
      profile_id: "erp_bc_1",
      name: "Dynamics BC EU",
      connector_kind: "DYNAMICS_BC",
      transport_mode: "ODATA_V4",
      health: "DEGRADED",
      last_event_at: "2026-12-14T07:55:00Z",
      error_count: 2,
      last_error: "HTTP 429 Retry-After 10s",
    },
    {
      profile_id: "erp_x3_1",
      name: "Sage X3 Lyon",
      connector_kind: "SAGE_X3",
      transport_mode: "CLASSIC_SOAP",
      health: "DISCONNECTED",
      last_event_at: null,
      error_count: 1,
      last_error: "Syracuse pool timeout",
    },
  ],
};

const INITIAL_PROFILES: ErpConnectorProfileRecord[] = [
  {
    id: "erp_sap_1",
    name: "SAP Plant 01",
    connector_kind: "SAP_IDOC",
    transport_mode: "IDOC_XML_HTTP",
    endpoint_url: "https://sap.internal.local:8443/idoc",
    callback_url: "https://sap.internal.local:8443/aleaud",
    secret_env_ref: "SAP_PLANT_01",
    options_json: '{"auth_mode":"basic"}',
    enabled: true,
    created_at: "2026-12-14T07:00:00Z",
    updated_at: "2026-12-14T07:00:00Z",
  },
  {
    id: "erp_bc_1",
    name: "Dynamics BC EU",
    connector_kind: "DYNAMICS_BC",
    transport_mode: "ODATA_V4",
    endpoint_url: "https://api.businesscentral.dynamics.com/v2.0/env",
    callback_url: null,
    secret_env_ref: "D365_BC_EU",
    options_json: '{"tenant_id":"t-1"}',
    enabled: true,
    created_at: "2026-12-14T07:00:00Z",
    updated_at: "2026-12-14T07:00:00Z",
  },
];

const INITIAL_MAPPINGS: ErpFieldMappingRecord[] = [
  {
    id: "efm_1",
    profile_id: "erp_sap_1",
    document_type: "DELVRY07",
    template_commit_id: null,
    pool_id: "pool_ship",
    rules: [
      {
        source_path: "E1EDL37/EXIDV",
        target_variable: "sscc",
        default_value: null,
        required: true,
      },
    ],
    enabled: true,
    created_at: "2026-12-14T07:05:00Z",
    updated_at: "2026-12-14T07:05:00Z",
  },
];

const INITIAL_SUBSCRIPTIONS: ErpSubscriptionStateRecord[] = [
  {
    id: "esb_1",
    profile_id: "erp_bc_1",
    subscription_id: "sub-bc-01",
    resource: "api/v2.0/companies(c1)/salesShipments",
    notification_url: "https://edge.internal/api/v1/erp/inbound/dynamics/bc/webhook/erp_bc_1",
    client_state_ref: "BC_CLIENT_STATE",
    expiration_date_time: "2026-12-17T08:00:00Z",
    last_renewed_at: "2026-12-14T08:00:00Z",
    last_renewal_status: "ACTIVE",
    last_error: null,
    created_at: "2026-12-14T07:00:00Z",
    updated_at: "2026-12-14T08:00:00Z",
  },
];

function makeApi(overrides: Partial<ErpPanelApi> = {}): ErpPanelApi {
  return {
    getErpStatus: vi.fn().mockResolvedValue(INITIAL_STATUS),
    listErpProfiles: vi.fn().mockResolvedValue(INITIAL_PROFILES),
    createErpProfile: vi.fn(async (input) => ({
      id: "erp_new_1",
      name: input.name,
      connector_kind: input.connector_kind,
      transport_mode: input.transport_mode,
      endpoint_url: input.endpoint_url,
      callback_url: input.callback_url ?? null,
      secret_env_ref: input.secret_env_ref ?? null,
      options_json: input.options_json,
      enabled: input.enabled,
      created_at: "2026-12-14T09:00:00Z",
      updated_at: "2026-12-14T09:00:00Z",
    })),
    updateErpProfile: vi.fn(async (profileId, input) => ({
      id: profileId,
      name: input.name,
      connector_kind: input.connector_kind,
      transport_mode: input.transport_mode,
      endpoint_url: input.endpoint_url,
      callback_url: input.callback_url ?? null,
      secret_env_ref: input.secret_env_ref ?? null,
      options_json: input.options_json,
      enabled: input.enabled,
      created_at: "2026-12-14T07:00:00Z",
      updated_at: "2026-12-14T09:05:00Z",
    })),
    deleteErpProfile: vi.fn().mockResolvedValue(undefined),
    testErpConnection: vi.fn(
      async (profileId): Promise<ErpTestConnectionResult> => ({
        profile_id: profileId,
        ok: true,
        latency_ms: 14,
        diagnostic: "HTTP 200 OK",
      }),
    ),
    listErpMappings: vi.fn().mockResolvedValue(INITIAL_MAPPINGS),
    upsertErpMapping: vi.fn(async (input) => ({
      id: "efm_new_1",
      profile_id: input.profile_id,
      document_type: input.document_type,
      template_commit_id: input.template_commit_id ?? null,
      pool_id: input.pool_id,
      rules: input.rules,
      enabled: input.enabled,
      created_at: "2026-12-14T09:10:00Z",
      updated_at: "2026-12-14T09:10:00Z",
    })),
    deleteErpMapping: vi.fn().mockResolvedValue(undefined),
    listErpSubscriptions: vi.fn().mockResolvedValue(INITIAL_SUBSCRIPTIONS),
    subscribeErpEvents: vi.fn(() => () => {}),
    ...overrides,
  };
}

describe("ERP health tones, receiver URLs, and profile validation", () => {
  it("maps health states to semantic badge tones", () => {
    expect(healthTone("CONNECTED")).toBe("optical");
    expect(healthTone("DEGRADED")).toBe("amber");
    expect(healthTone("DISCONNECTED")).toBe("safety");
    expect(healthTone("DISABLED")).toBe("neutral");
    expect(SAFETY_RED_HEX).toBe("#EF4444");
  });

  it("derives copyable inbound receiver URLs only for inbound-capable connectors", () => {
    expect(buildInboundReceiverUrl("SAP_IDOC", "erp_sap_1", "https://edge.local")).toBe(
      "https://edge.local/api/v1/erp/inbound/sap/idoc/erp_sap_1",
    );
    expect(buildInboundReceiverUrl("DYNAMICS_BC", "erp_bc_1", "https://edge.local/")).toBe(
      "https://edge.local/api/v1/erp/inbound/dynamics/bc/webhook/erp_bc_1",
    );
    expect(buildInboundReceiverUrl("DYNAMICS_FSCM", "erp_fscm_1", "https://edge.local")).toBe(
      "https://edge.local/api/v1/erp/inbound/dynamics/fscm/events/erp_fscm_1",
    );
    expect(buildInboundReceiverUrl("SAP_BC_XOM", "erp_xom_1", "https://edge.local")).toBeNull();
    expect(buildInboundReceiverUrl("SAGE_X3", "erp_x3_1", "https://edge.local")).toBeNull();
  });

  it("validates connector profile fields and rejects non-reference secret strings", () => {
    const valid = {
      name: "SAP Plant 01",
      connector_kind: "SAP_IDOC" as const,
      transport_mode: "IDOC_XML_HTTP" as const,
      endpoint_url: "https://sap.internal.local:8443/idoc",
      callback_url: "https://sap.internal.local:8443/aleaud",
      secret_env_ref: "SAP_PLANT_01",
      options_json: '{"auth_mode":"basic"}',
      enabled: true,
    };
    expect(validateErpProfileForm(valid)).toEqual({});
    expect(validateErpProfileForm({ ...valid, name: "   " }).name).toMatch(/required/i);
    expect(validateErpProfileForm({ ...valid, endpoint_url: "ftp://sap" }).endpoint_url).toMatch(
      /https?:\/\//i,
    );
    expect(
      validateErpProfileForm({ ...valid, secret_env_ref: "user:pass@secret!" }).secret_env_ref,
    ).toMatch(/letters, digits/i);
    expect(validateErpProfileForm({ ...valid, options_json: "[]" }).options_json).toMatch(
      /JSON object/i,
    );
  });
});

describe("ErpPanel live status, SSE reconnect, and CRUD", () => {
  it("renders live connector cards, updates on erp_status SSE, and re-fetches on SSE reconnect", async () => {
    let pushEvent: ((event: ErpStatusEvent) => void) | null = null;
    let pushState: ((connected: boolean) => void) | null = null;
    const api = makeApi({
      subscribeErpEvents: vi.fn((onEvent, onStateChange) => {
        pushEvent = onEvent;
        pushState = onStateChange ?? null;
        return () => {};
      }),
    });

    render(<ErpPanel api={api} pollMs={60_000} baseOrigin="https://edge.local" />);

    const sapCard = await screen.findByTestId("erp-connector-erp_sap_1");
    expect(within(sapCard).getByText("SAP Plant 01")).toBeInTheDocument();
    expect(screen.getByTestId("erp-health-erp_sap_1")).toHaveAttribute("data-tone", "optical");

    const x3Health = screen.getByTestId("erp-health-erp_x3_1");
    expect(x3Health).toHaveAttribute("data-tone", "safety");
    expect(x3Health).toHaveStyle({
      backgroundColor: SAFETY_RED_HEX,
      color: "var(--color-thermal-orange-ink)",
    });
    expect(x3Health.querySelector("svg")).not.toBeNull();

    act(() => {
      pushEvent?.({
        type: "erp_status",
        profile_id: "erp_sap_1",
        name: "SAP Plant 01",
        connector_kind: "SAP_IDOC",
        transport_mode: "IDOC_XML_HTTP",
        health: "DEGRADED",
        last_event_at: "2026-12-14T09:15:00Z",
        error_count: 1,
        last_error: "ALEAUD callback 503",
      });
    });

    expect(screen.getByTestId("erp-health-erp_sap_1")).toHaveAttribute("data-tone", "amber");
    expect(screen.getByTestId("erp-errors-erp_sap_1")).toHaveTextContent("1");
    expect(screen.getByTestId("erp-event-log")).toHaveTextContent(/SAP Plant 01.*DEGRADED/);

    const statusCallsBeforeReconnect = (api.getErpStatus as ReturnType<typeof vi.fn>).mock.calls.length;
    act(() => {
      pushState?.(false);
    });
    expect(screen.getByTestId("erp-live-indicator")).toHaveTextContent("Disconnected");
    act(() => {
      pushState?.(true);
    });
    expect(screen.getByTestId("erp-live-indicator")).toHaveTextContent("Live");
    await waitFor(() => {
      expect((api.getErpStatus as ReturnType<typeof vi.fn>).mock.calls.length).toBeGreaterThan(
        statusCallsBeforeReconnect,
      );
    });
  });

  it("creates profiles without plaintext secrets, copies receiver URLs, and tests connection", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText },
      configurable: true,
    });
    const api = makeApi();
    render(<ErpPanel api={api} pollMs={60_000} baseOrigin="https://edge.local" />);

    await screen.findByTestId("erp-profile-list");
    expect(screen.getByTestId("erp-receiver-url-erp_sap_1")).toHaveTextContent(
      "https://edge.local/api/v1/erp/inbound/sap/idoc/erp_sap_1",
    );

    fireEvent.click(screen.getByTestId("erp-copy-url-erp_sap_1"));
    await waitFor(() => {
      expect(writeText).toHaveBeenCalledWith(
        "https://edge.local/api/v1/erp/inbound/sap/idoc/erp_sap_1",
      );
    });

    fireEvent.click(screen.getByTestId("erp-test-connection-erp_sap_1"));
    const testResult = await screen.findByTestId("erp-test-result-erp_sap_1");
    expect(testResult).toHaveTextContent(/OK.*14 ms.*HTTP 200 OK/);

    fireEvent.change(screen.getByLabelText("Connector Name"), { target: { value: "Sage X3 Paris" } });
    fireEvent.change(screen.getByLabelText("Connector Kind"), { target: { value: "SAGE_X3" } });
    fireEvent.change(screen.getByLabelText("Transport Mode"), { target: { value: "SYRACUSE_REST" } });
    fireEvent.change(screen.getByLabelText("Endpoint URL"), {
      target: { value: "https://syracuse.local/api1/x3/erp" },
    });
    fireEvent.change(screen.getByLabelText("Logical Secret Reference"), {
      target: { value: "SAGE_X3_PARIS" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Save Profile" }));

    await waitFor(() => {
      expect(api.createErpProfile).toHaveBeenCalledWith(
        expect.objectContaining({
          name: "Sage X3 Paris",
          connector_kind: "SAGE_X3",
          transport_mode: "SYRACUSE_REST",
          endpoint_url: "https://syracuse.local/api1/x3/erp",
          secret_env_ref: "SAGE_X3_PARIS",
          enabled: true,
        }),
      );
    });
    expect(screen.queryByLabelText(/password|token|secret value/i)).not.toBeInTheDocument();
  });

  it("creates and deletes field mappings and shows webhook subscriptions", async () => {
    const api = makeApi();
    render(<ErpPanel api={api} pollMs={60_000} baseOrigin="https://edge.local" />);

    const mappingList = await screen.findByTestId("erp-mapping-list");
    expect(within(mappingList).getByText(/DELVRY07/)).toBeInTheDocument();
    expect(screen.getByTestId("erp-subscription-list")).toHaveTextContent(/salesShipments/);

    fireEvent.change(screen.getByLabelText("Mapping Profile"), { target: { value: "erp_sap_1" } });
    fireEvent.change(screen.getByLabelText("Document / Event Type"), { target: { value: "WMMBID02" } });
    fireEvent.change(screen.getByLabelText("Target Printer Pool ID"), { target: { value: "pool_wh" } });
    fireEvent.change(screen.getByLabelText("Rule 1 Source Path"), { target: { value: "E1MBXYI/MATNR" } });
    fireEvent.change(screen.getByLabelText("Rule 1 Target Variable"), { target: { value: "sku" } });
    fireEvent.click(screen.getByRole("button", { name: "Save Mapping" }));

    await waitFor(() => {
      expect(api.upsertErpMapping).toHaveBeenCalledWith(
        expect.objectContaining({
          profile_id: "erp_sap_1",
          document_type: "WMMBID02",
          pool_id: "pool_wh",
          rules: [
            {
              source_path: "E1MBXYI/MATNR",
              target_variable: "sku",
              default_value: null,
              required: false,
            },
          ],
          enabled: true,
        }),
      );
    });

    fireEvent.click(screen.getByRole("button", { name: "Delete mapping DELVRY07" }));
    await waitFor(() => {
      expect(api.deleteErpMapping).toHaveBeenCalledWith("efm_1");
    });
  });

  it("surfaces Community 403 Enterprise gating error clearly", async () => {
    const api = makeApi({
      getErpStatus: vi.fn().mockRejectedValue(new Error("ERP Bridge requires the Enterprise edition")),
      listErpProfiles: vi.fn().mockRejectedValue(new Error("ERP Bridge requires the Enterprise edition")),
      listErpMappings: vi.fn().mockRejectedValue(new Error("ERP Bridge requires the Enterprise edition")),
      listErpSubscriptions: vi
        .fn()
        .mockRejectedValue(new Error("ERP Bridge requires the Enterprise edition")),
    });
    render(<ErpPanel api={api} pollMs={60_000} baseOrigin="https://edge.local" />);
    const err = await screen.findByTestId("erp-status-error");
    expect(err).toHaveTextContent(/Enterprise/i);
  });
});

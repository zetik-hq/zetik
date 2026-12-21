import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import type {
  OtBridgeStatus,
  OtEscalationPolicyRecord,
  OtHandshakeEvent,
  OtPlcProfileRecord,
  OtVisionCameraRecord,
} from "../types.js";
import {
  OtPanel,
  SAFETY_RED_HEX,
  gradeTone,
  needsDiverterWarning,
  validateCameraForm,
  validateProfileForm,
  type OtPanelApi,
} from "./OtPanel.js";

const STATUS: OtBridgeStatus = {
  enabled: true,
  lines: [
    {
      line_id: "line-opcua",
      protocol: "OPC_UA",
      plc_connected: true,
      last_vision_grade: "A",
      consecutive_failures: 0,
    },
    {
      line_id: "line-modbus",
      protocol: "MODBUS",
      plc_connected: false,
      last_vision_grade: "F",
      consecutive_failures: 2,
      coder: {
        endpoint_id: "coder-vj",
        protocol: "CODER_VIDEOJET",
        state: "FAULT",
        ink_percent: 8,
        makeup_percent: 55,
        fault_code: "E42",
      },
    },
    {
      line_id: "line-spb",
      protocol: "SPARKPLUG_B",
      plc_connected: true,
      last_vision_grade: null,
      consecutive_failures: 0,
      coder: {
        endpoint_id: "coder-markem",
        protocol: "CODER_MARKEM",
        state: "READY",
        ribbon_percent: 73,
      },
    },
  ],
};

function policyRecord(
  lineId: string,
  overrides: Partial<OtEscalationPolicyRecord["policy"]> = {},
): OtEscalationPolicyRecord {
  return {
    line_id: lineId,
    policy: {
      grade_c_action: "WARN_ONLY",
      diverter_enabled: false,
      failover_after_consecutive_failures: 3,
      ...overrides,
    },
    updated_at: null,
  };
}

function makeApi(overrides: Partial<OtPanelApi> = {}): OtPanelApi {
  return {
    getOtStatus: vi.fn().mockResolvedValue(STATUS),
    listOtProfiles: vi.fn().mockResolvedValue([] as OtPlcProfileRecord[]),
    createOtProfile: vi.fn(async (input) => ({
      id: "prof-1",
      line_id: input.profile.line_id,
      protocol: input.profile.protocol,
      endpoint_url: input.endpoint_url,
      pool_id: input.pool_id,
      profile: input.profile,
      enabled: input.enabled,
      created_at: "2026-12-14T08:00:00Z",
      updated_at: "2026-12-14T08:00:00Z",
    })),
    deleteOtProfile: vi.fn().mockResolvedValue(undefined),
    listOtCameras: vi.fn().mockResolvedValue([] as OtVisionCameraRecord[]),
    createOtCamera: vi.fn(async (input) => ({
      ...input,
      id: "cam-1",
      created_at: "2026-12-14T08:00:00Z",
      updated_at: "2026-12-14T08:00:00Z",
    })),
    deleteOtCamera: vi.fn().mockResolvedValue(undefined),
    getOtEscalationPolicy: vi.fn(async (lineId: string) => policyRecord(lineId)),
    putOtEscalationPolicy: vi.fn(async (lineId, policy) => ({
      line_id: lineId,
      policy,
      updated_at: "2026-12-14T08:00:00Z",
    })),
    subscribeOtEvents: vi.fn(() => () => {}),
    ...overrides,
  };
}

describe("ISO Grade tones and the diverter-less rule", () => {
  it("maps A/B to green, C to amber and D/F to Safety Red", () => {
    expect(gradeTone("A")).toBe("optical");
    expect(gradeTone("B")).toBe("optical");
    expect(gradeTone("C")).toBe("amber");
    expect(gradeTone("D")).toBe("safety");
    expect(gradeTone("F")).toBe("safety");
    expect(SAFETY_RED_HEX).toBe("#EF4444");
  });

  it("warns only without a diverter and with a threshold above one", () => {
    const base = { grade_c_action: "WARN_ONLY" as const };
    expect(
      needsDiverterWarning({ ...base, diverter_enabled: false, failover_after_consecutive_failures: 3 }),
    ).toBe(true);
    expect(
      needsDiverterWarning({ ...base, diverter_enabled: false, failover_after_consecutive_failures: 1 }),
    ).toBe(false);
    expect(
      needsDiverterWarning({ ...base, diverter_enabled: true, failover_after_consecutive_failures: 3 }),
    ).toBe(false);
  });
});

describe("form validation", () => {
  const profile = {
    line_id: "line-1",
    protocol: "OPC_UA" as const,
    endpoint_url: "opc.tcp://10.0.0.5:4840/zetik",
    pool_id: "pool-1",
    trigger_seq: "ns=2;s=Line1.TriggerSeq",
    ack_seq: "ns=2;s=Line1.AckSeq",
    reject_code: "ns=2;s=Line1.RejectCode",
    line_stop: "ns=2;s=Line1.LineStop",
    variables: { serial: "ns=2;s=Line1.Serial" },
  };

  it("accepts a complete OPC-UA profile", () => {
    expect(validateProfileForm(profile)).toEqual({});
  });

  it("names each invalid profile field", () => {
    expect(validateProfileForm({ ...profile, line_id: " " }).line_id).toMatch(/required/i);
    expect(validateProfileForm({ ...profile, line_id: "x".repeat(65) }).line_id).toMatch(/64/);
    expect(validateProfileForm({ ...profile, endpoint_url: "http://plc" }).endpoint_url).toMatch(
      /opc\.tcp:\/\//,
    );
    expect(
      validateProfileForm({ ...profile, protocol: "MODBUS", endpoint_url: "10.0.0.5" }).endpoint_url,
    ).toMatch(/host:port/);
    expect(
      validateProfileForm({ ...profile, protocol: "MODBUS", endpoint_url: "10.0.0.5:502" }).endpoint_url,
    ).toBeUndefined();
    expect(
      validateProfileForm({ ...profile, protocol: "MODBUS_SERVER", endpoint_url: "127.0.0.1:502" })
        .endpoint_url,
    ).toBeUndefined();
    expect(
      validateProfileForm({ ...profile, protocol: "MODBUS_SERVER", endpoint_url: "[::1]:15021" })
        .endpoint_url,
    ).toBeUndefined();
    expect(
      validateProfileForm({ ...profile, protocol: "MODBUS_SERVER", endpoint_url: "127.0.0.1:0" })
        .endpoint_url,
    ).toMatch(/host:port/);
    expect(
      validateProfileForm({ ...profile, protocol: "MODBUS_SERVER", endpoint_url: "[::1]:0" })
        .endpoint_url,
    ).toMatch(/host:port/);
    expect(
      validateProfileForm({ ...profile, protocol: "MODBUS_SERVER", endpoint_url: "127.0.0.1:70000" })
        .endpoint_url,
    ).toMatch(/host:port/);
    expect(
      validateProfileForm({ ...profile, protocol: "MODBUS_SERVER", endpoint_url: "[::1]:70000" })
        .endpoint_url,
    ).toMatch(/host:port/);
    expect(
      validateProfileForm({ ...profile, protocol: "SPARKPLUG_B", endpoint_url: "broker:1883" })
        .endpoint_url,
    ).toMatch(/group\/node/);
    expect(validateProfileForm({ ...profile, ack_seq: "" }).ack_seq).toMatch(/required/i);
  });

  it("checks the camera port range and required fields", () => {
    const camera = {
      line_id: "line-1",
      name: "Cam",
      vendor: "KEYENCE" as const,
      host: "10.0.0.9",
      port: "8500",
      printer_endpoint_id: "",
    };
    expect(validateCameraForm(camera)).toEqual({});
    expect(validateCameraForm({ ...camera, port: "0" }).port).toMatch(/1.*65535/);
    expect(validateCameraForm({ ...camera, port: "70000" }).port).toMatch(/1.*65535/);
    expect(validateCameraForm({ ...camera, host: "" }).host).toMatch(/required/i);
  });
});

describe("OtPanel live status", () => {
  it("renders PLC and Inline Coder cards with color-coded ISO Grade badges", async () => {
    render(<OtPanel api={makeApi()} pollMs={60_000} />);

    const opcua = await screen.findByTestId("ot-line-line-opcua");
    expect(within(opcua).getByText("OPC-UA")).toBeInTheDocument();
    expect(within(opcua).getByText(/PLC connected/i)).toBeInTheDocument();
    expect(screen.getByTestId("ot-grade-line-opcua")).toHaveAttribute("data-tone", "optical");

    const modbus = screen.getByTestId("ot-line-line-modbus");
    expect(within(modbus).getByText("Modbus TCP")).toBeInTheDocument();
    expect(within(modbus).getByText(/PLC offline/i)).toBeInTheDocument();
    const fGrade = screen.getByTestId("ot-grade-line-modbus");
    expect(fGrade).toHaveAttribute("data-tone", "safety");
    expect(fGrade).toHaveStyle({
      backgroundColor: SAFETY_RED_HEX,
      color: "var(--color-thermal-orange-ink)",
    });
    expect(fGrade.querySelector("svg")).not.toBeNull();
    expect(fGrade).toHaveTextContent("F");

    const coder = screen.getByTestId("ot-coder-line-modbus");
    expect(within(coder).getByText("Videojet")).toBeInTheDocument();
    expect(within(coder).getByText("FAULT")).toBeInTheDocument();
    expect(within(coder).getByText("E42")).toBeInTheDocument();
    expect(within(coder).getByLabelText("Ink 8%")).toBeInTheDocument();
    expect(within(coder).getByLabelText("Makeup 55%")).toBeInTheDocument();

    const spb = screen.getByTestId("ot-line-line-spb");
    expect(within(spb).getByText("Sparkplug B")).toBeInTheDocument();
    expect(screen.getByTestId("ot-grade-line-spb")).toHaveTextContent(/no read/i);
    expect(within(screen.getByTestId("ot-coder-line-spb")).getByText("Markem")).toBeInTheDocument();
    expect(within(screen.getByTestId("ot-coder-line-spb")).getByLabelText("Ribbon 73%")).toBeInTheDocument();
  });

  it("moves a grade badge live on ot_handshake events", async () => {
    let push: ((event: OtHandshakeEvent) => void) | null = null;
    const api = makeApi({
      subscribeOtEvents: vi.fn((onEvent) => {
        push = onEvent;
        return () => {};
      }),
    });
    render(<OtPanel api={api} pollMs={60_000} />);
    await screen.findByTestId("ot-line-line-opcua");

    act(() => {
      push?.({
        type: "ot_handshake",
        line_id: "line-opcua",
        protocol: "OPC_UA",
        trigger_seq: 7,
        phase: "VISION_VERIFIED",
        grade: "C",
        replayed: false,
      });
    });
    expect(screen.getByTestId("ot-grade-line-opcua")).toHaveAttribute("data-tone", "amber");
    expect(screen.getByTestId("ot-event-log")).toHaveTextContent(/line-opcua.*#7.*VISION_VERIFIED.*C/);

    act(() => {
      push?.({
        type: "ot_handshake",
        line_id: "line-opcua",
        protocol: "OPC_UA",
        trigger_seq: 8,
        phase: "VISION_VERIFIED",
        grade: "D",
        replayed: false,
      });
    });
    expect(screen.getByTestId("ot-grade-line-opcua")).toHaveAttribute("data-tone", "safety");
    expect(screen.getByTestId("ot-grade-line-opcua")).toHaveStyle({ backgroundColor: SAFETY_RED_HEX });
  });

  it("explains a disabled bridge", async () => {
    render(
      <OtPanel
        api={makeApi({ getOtStatus: vi.fn().mockResolvedValue({ enabled: false, lines: [] }) })}
        pollMs={60_000}
      />,
    );
    expect(await screen.findByText(/OT Bridge is disabled/i)).toBeInTheDocument();
  });
});

describe("OtPanel forms", () => {
  it("shows the diverter-less warning and applies the Strict Pharma preset", async () => {
    const api = makeApi();
    render(<OtPanel api={api} pollMs={60_000} />);
    await screen.findByTestId("ot-line-line-opcua");

    fireEvent.change(screen.getByLabelText("Policy Line ID"), { target: { value: "line-opcua" } });
    fireEvent.click(screen.getByRole("button", { name: /Load Policy/i }));
    await waitFor(() => expect(api.getOtEscalationPolicy).toHaveBeenCalledWith("line-opcua"));

    expect(await screen.findByTestId("diverter-less-warning")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: /Strict Pharma/i }));
    expect(screen.getByLabelText("Failover After Consecutive Failures")).toHaveValue(1);
    expect(screen.queryByTestId("diverter-less-warning")).not.toBeInTheDocument();
    await waitFor(() =>
      expect(api.putOtEscalationPolicy).toHaveBeenCalledWith("line-opcua", {
        grade_c_action: "WARN_ONLY",
        diverter_enabled: false,
        failover_after_consecutive_failures: 1,
      }),
    );
    expect(await screen.findByText(/Strict Pharma policy saved for line-opcua/i)).toBeInTheDocument();
  });

  it("refuses an out-of-range failover threshold without calling the API", async () => {
    const api = makeApi();
    render(<OtPanel api={api} pollMs={60_000} />);
    await screen.findByTestId("ot-line-line-opcua");

    fireEvent.change(screen.getByLabelText("Policy Line ID"), { target: { value: "line-opcua" } });
    fireEvent.change(screen.getByLabelText("Failover After Consecutive Failures"), {
      target: { value: "0" },
    });
    fireEvent.click(screen.getByRole("button", { name: /Save Policy/i }));
    expect(await screen.findByText(/between 1 and 255/i)).toBeInTheDocument();
    expect(api.putOtEscalationPolicy).not.toHaveBeenCalled();
  });

  it("creates a PLC handshake profile and blocks an invalid endpoint", async () => {
    const api = makeApi();
    render(<OtPanel api={api} pollMs={60_000} />);
    await screen.findByTestId("ot-line-line-opcua");

    fireEvent.change(screen.getByLabelText("Profile Line ID"), { target: { value: "line-9" } });
    fireEvent.change(screen.getByLabelText("PLC Endpoint"), { target: { value: "http://plc" } });
    fireEvent.change(screen.getByLabelText("Printer Pool ID"), { target: { value: "pool-1" } });
    fireEvent.click(screen.getByRole("button", { name: /Save Profile/i }));
    expect(await screen.findByText(/opc\.tcp:\/\//)).toBeInTheDocument();
    expect(api.createOtProfile).not.toHaveBeenCalled();

    fireEvent.change(screen.getByLabelText("PLC Endpoint"), {
      target: { value: "opc.tcp://127.0.0.1:4840/zetik" },
    });
    fireEvent.click(screen.getByRole("button", { name: /Save Profile/i }));
    await waitFor(() => expect(api.createOtProfile).toHaveBeenCalledTimes(1));
    const input = vi.mocked(api.createOtProfile).mock.calls[0]?.[0];
    expect(input?.endpoint_url).toBe("opc.tcp://127.0.0.1:4840/zetik");
    expect(input?.pool_id).toBe("pool-1");
    expect(input?.profile).toMatchObject({
      line_id: "line-9",
      protocol: "OPC_UA",
      trigger_seq: "ns=2;s=Line1.TriggerSeq",
      variables: { lot: "ns=2;s=Line1.Lot", serial: "ns=2;s=Line1.Serial" },
    });
    expect(await screen.findByText(/Profile for line-9 saved/i)).toBeInTheDocument();
  });

  it("registers a vision camera endpoint", async () => {
    const api = makeApi();
    render(<OtPanel api={api} pollMs={60_000} />);
    await screen.findByTestId("ot-line-line-opcua");

    fireEvent.change(screen.getByLabelText("Camera Line ID"), { target: { value: "line-9" } });
    fireEvent.change(screen.getByLabelText("Camera Name"), { target: { value: "Keyence 1" } });
    fireEvent.change(screen.getByLabelText("Camera Host"), { target: { value: "127.0.0.1" } });
    fireEvent.change(screen.getByLabelText("Camera Port"), { target: { value: "8500" } });
    fireEvent.change(screen.getByLabelText("Graded Printer ID"), { target: { value: "prt-1" } });
    fireEvent.click(screen.getByRole("button", { name: /Add Camera/i }));
    await waitFor(() =>
      expect(api.createOtCamera).toHaveBeenCalledWith({
        line_id: "line-9",
        name: "Keyence 1",
        vendor: "KEYENCE",
        host: "127.0.0.1",
        port: 8500,
        printer_endpoint_id: "prt-1",
        enabled: true,
      }),
    );
    expect(await screen.findByText(/Camera "Keyence 1" added/i)).toBeInTheDocument();
  });
});

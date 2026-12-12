import "@testing-library/jest-dom/vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { HubFountainFrameResponse, HubLicenseView } from "../types.js";
import { LicensePanel, type LicensePanelApi } from "./LicensePanel.js";

const DAY_MS = 86_400_000;
const NOW_MS = 1_800_000_000_000;

const VALID: HubLicenseView = {
  status: "valid",
  enterprise_features_locked: false,
  edition: "enterprise",
  license_id: "lic-hub-001",
  tenant_id: "ten-1",
  max_sites: 5,
  hardware_fingerprint: "HUB-FP-0001",
  hardware_fingerprint_qr_svg: '<svg xmlns="http://www.w3.org/2000/svg"><path d="M0 0h1v1H0z"/></svg>',
  expires_at_unix_ms: NOW_MS + 30 * DAY_MS,
  grace_ends_at_unix_ms: null,
  expired_at_unix_ms: null,
  grace_reason: null,
  allows_new_site_enrollment: true,
  enrolled_sites: 3,
  fountain: null,
};

function api(overrides: Partial<LicensePanelApi> = {}): LicensePanelApi {
  return {
    getLicense: vi.fn().mockResolvedValue(VALID),
    uploadZlic: vi.fn().mockResolvedValue(VALID),
    importDelegation: vi.fn().mockResolvedValue({ cert_id: "ldc-1", license: VALID }),
    submitFountainFrame: vi.fn(),
    resetFountain: vi.fn().mockResolvedValue(undefined),
    ...overrides,
  };
}

describe("Hub LicensePanel", () => {
  it("shows fleet license status, max_sites usage and the fingerprint QR", async () => {
    render(<LicensePanel api={api()} nowMs={NOW_MS} />);

    expect(await screen.findByTestId("hub-license-status")).toHaveTextContent(/valid/i);
    expect(screen.getByTestId("hub-license-sites")).toHaveTextContent("3 / 5");
    expect(screen.getByTestId("hub-license-fingerprint")).toHaveTextContent("HUB-FP-0001");
    const qr = screen.getByAltText("Hub Hardware Fingerprint QR code") as HTMLImageElement;
    expect(qr.src.startsWith("data:image/svg+xml,")).toBe(true);
    expect(screen.queryByTestId("hub-license-grace-countdown")).toBeNull();
  });

  it("counts down the grace period and flags a full site cap", async () => {
    const grace: HubLicenseView = {
      ...VALID,
      status: "grace",
      grace_reason: "expiry",
      grace_ends_at_unix_ms: NOW_MS + 2 * DAY_MS + 1,
      allows_new_site_enrollment: false,
      enrolled_sites: 5,
    };
    render(<LicensePanel api={api({ getLicense: vi.fn().mockResolvedValue(grace) })} nowMs={NOW_MS} />);

    expect(await screen.findByTestId("hub-license-grace-countdown")).toHaveTextContent(
      "3 days left",
    );
    expect(screen.getByTestId("hub-license-sites")).toHaveTextContent("5 / 5");
    expect(screen.getByText(/New Edge sites cannot enroll/)).toBeInTheDocument();
  });

  it("uploads a .zlic and a delegation certificate", async () => {
    const user = userEvent.setup();
    const client = api();
    render(<LicensePanel api={client} nowMs={NOW_MS} />);
    await screen.findByTestId("hub-license-status");

    const zlic = new File([new Uint8Array([1, 2, 3])], "hub.zlic");
    await user.upload(screen.getByTestId("hub-zlic-file-input"), zlic);
    await waitFor(() => expect(client.uploadZlic).toHaveBeenCalledWith(zlic));
    expect(await screen.findByText(/License lic-hub-001 installed/)).toBeInTheDocument();

    const cert = new File([new Uint8Array([9])], "delegation.ldc");
    await user.upload(screen.getByTestId("hub-delegation-file-input"), cert);
    await waitFor(() => expect(client.importDelegation).toHaveBeenCalledWith(cert));
    expect(await screen.findByText(/Delegation certificate ldc-1 imported/)).toBeInTheDocument();
  });

  it("activates from Fountain frames with streaming received / k progress", async () => {
    const user = userEvent.setup();
    const community: HubLicenseView = { ...VALID, status: "community", license_id: null };
    const answers: HubFountainFrameResponse[] = [
      { complete: false, progress: { recovered: 1, needed: 2 }, license: community },
      { complete: true, progress: null, license: VALID },
    ];
    const submitFountainFrame = vi.fn(async (frame: string) => {
      const next = answers.shift();
      if (!next) throw new Error(`unexpected frame ${frame}`);
      return next;
    });
    render(
      <LicensePanel
        api={api({ getLicense: vi.fn().mockResolvedValue(community), submitFountainFrame })}
        nowMs={NOW_MS}
      />,
    );
    await screen.findByTestId("hub-license-status");

    await user.click(screen.getByTestId("hub-fountain-frames-input"));
    await user.paste("ZTKF1:00000001:1/2:10:AA\nZTKF1:00000001:2/2:10:BB");
    await user.click(screen.getByRole("button", { name: /Ingest frames/i }));

    expect(await screen.findByText(/License lic-hub-001 activated from 2 frame/)).toBeInTheDocument();
    expect(screen.getByTestId("hub-license-status")).toHaveTextContent(/valid/i);
  });

  it("switches the Fountain guidance to High-Legibility mode", async () => {
    const user = userEvent.setup();
    render(<LicensePanel api={api()} nowMs={NOW_MS} />);
    await screen.findByTestId("hub-license-status");

    const guidance = screen.getByTestId("hub-high-legibility-guidance");
    expect(guidance).toHaveTextContent(/Standard frames/);
    await user.click(screen.getByRole("switch", { name: /High-Legibility mode/i }));
    expect(guidance).toHaveTextContent(/High-Legibility frames/);
    expect(screen.getByRole("switch", { name: /High-Legibility mode/i })).toHaveAttribute(
      "aria-checked",
      "true",
    );
  });
});

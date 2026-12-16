import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { EdgeApiError } from "../api.js";
import type {
  FountainFrameResponse,
  LicenseView,
  ZfixApplyResult,
  ZfixPreview,
} from "../types.js";
import { AirGapPanel, type AirGapPanelApi } from "./AirGapPanel.js";
import { LicenseBanner, graceDaysLeft } from "./LicenseBanner.js";

const DAY_MS = 86_400_000;
const NOW_MS = Date.UTC(2026, 11, 12, 12, 0, 0);

function license(overrides: Partial<LicenseView> = {}): LicenseView {
  return {
    status: "community",
    enterprise_features_locked: true,
    edition: "community",
    license_id: null,
    tenant_id: null,
    max_sites: null,
    hardware_fingerprint: "NODE-1R10-PR8Z-XGHS",
    hardware_fingerprint_qr_svg: '<svg xmlns="http://www.w3.org/2000/svg"><path d="M0,0h1v1h-1z"/></svg>',
    expires_at_unix_ms: null,
    grace_ends_at_unix_ms: null,
    grace_reason: null,
    expired_at_unix_ms: null,
    fountain: null,
    ...overrides,
  };
}

const VALID = license({
  status: "valid",
  enterprise_features_locked: false,
  edition: "enterprise",
  license_id: "lic-e2e-valid",
  tenant_id: "tenant-e2e",
  max_sites: 5,
  expires_at_unix_ms: NOW_MS + 300 * DAY_MS,
});

const PREVIEW: ZfixPreview = {
  patch_id: "zfix-e2e-0001",
  summary: "Retune the line printer to 300 dpi",
  digest_sha512: "ab12cd34ef56".padEnd(128, "0"),
  token: "tok-1",
  token_expires_at_unix_ms: NOW_MS + 300_000,
  changes: [
    {
      resource_kind: "printer_endpoint",
      resource_id: "prn-1",
      field: "dpi",
      before: "203",
      after: "300",
    },
  ],
};

function makeApi(overrides: Partial<AirGapPanelApi> = {}): AirGapPanelApi {
  return {
    uploadZlic: vi.fn(async () => VALID),
    importDelegation: vi.fn(async () => ({ cert_id: "ldc-e2e-0001", license: license() })),
    submitFountainFrame: vi.fn(async () => {
      throw new Error("unexpected frame");
    }),
    resetFountain: vi.fn(async () => {}),
    exportZdiag: vi.fn(async () => ({
      blob: new Blob(["zdiag"]),
      filename: "flight-recorder.zdiag",
    })),
    previewZfix: vi.fn(async () => PREVIEW),
    applyZfix: vi.fn(
      async (): Promise<ZfixApplyResult> => ({
        patch_id: PREVIEW.patch_id,
        digest_sha512: PREVIEW.digest_sha512,
        ledger_seq_no: 42,
        changes: PREVIEW.changes,
        imported_commits: [],
      }),
    ),
    ...overrides,
  };
}

function renderPanel(api: AirGapPanelApi, current: LicenseView = license()) {
  const onLicenseChange = vi.fn();
  const onDownload = vi.fn();
  render(
    <AirGapPanel
      license={current}
      api={api}
      onLicenseChange={onLicenseChange}
      onDownload={onDownload}
    />,
  );
  return { onLicenseChange, onDownload };
}

describe("LicenseBanner", () => {
  it("renders nothing for community and valid licenses", () => {
    const { container, rerender } = render(
      <LicenseBanner license={license()} nowMs={NOW_MS} />,
    );
    expect(container).toBeEmptyDOMElement();
    rerender(<LicenseBanner license={VALID} nowMs={NOW_MS} />);
    expect(container).toBeEmptyDOMElement();
  });

  it("shows a non-blocking grace countdown that states printing continues", () => {
    render(
      <LicenseBanner
        license={license({
          status: "grace",
          grace_ends_at_unix_ms: NOW_MS + 12 * DAY_MS + 1,
          grace_reason: "expired",
        })}
        nowMs={NOW_MS}
      />,
    );
    const banner = screen.getByTestId("license-grace-banner");
    expect(banner).toHaveAttribute("role", "status");
    expect(banner).toHaveTextContent("13 day(s) left");
    expect(banner).toHaveTextContent("Printing continues");
  });

  it("shows an expired banner that locks enterprise features but keeps printing", () => {
    render(
      <LicenseBanner
        license={license({ status: "expired", expired_at_unix_ms: NOW_MS - DAY_MS })}
        nowMs={NOW_MS}
      />,
    );
    const banner = screen.getByTestId("license-expired-banner");
    expect(banner).toHaveTextContent("Enterprise features are locked");
    expect(banner).toHaveTextContent("Printing continues");
  });

  it("can be dismissed without blocking the cockpit", () => {
    render(
      <LicenseBanner license={license({ status: "expired" })} nowMs={NOW_MS} />,
    );
    fireEvent.click(screen.getByRole("button", { name: /dismiss/i }));
    expect(screen.queryByTestId("license-expired-banner")).not.toBeInTheDocument();
  });

  it("rounds the grace countdown up and never goes negative", () => {
    expect(graceDaysLeft(NOW_MS + DAY_MS / 2, NOW_MS)).toBe(1);
    expect(graceDaysLeft(NOW_MS - DAY_MS, NOW_MS)).toBe(0);
    expect(graceDaysLeft(null, NOW_MS)).toBeNull();
  });
});

describe("AirGapPanel", () => {
  it("displays the Hardware Fingerprint and its offline QR code as an image", () => {
    renderPanel(makeApi());
    expect(screen.getByTestId("hardware-fingerprint")).toHaveTextContent(
      "NODE-1R10-PR8Z-XGHS",
    );
    const qr = screen.getByRole("img", { name: /hardware fingerprint qr/i });
    expect(qr.getAttribute("src")).toMatch(/^data:image\/svg\+xml,/);
  });

  it("uploads a .zlic file and reports the new license", async () => {
    const api = makeApi();
    const { onLicenseChange } = renderPanel(api);
    const file = new File([new Uint8Array([1, 2, 3])], "valid.zlic");
    fireEvent.change(screen.getByTestId("zlic-file-input"), { target: { files: [file] } });
    await waitFor(() => expect(onLicenseChange).toHaveBeenCalledWith(VALID));
    expect(api.uploadZlic).toHaveBeenCalledWith(file);
    expect(screen.getByTestId("airgap-message")).toHaveTextContent("lic-e2e-valid");
  });

  it("imports a License Delegation Certificate", async () => {
    const api = makeApi();
    renderPanel(api);
    const file = new File(["ldc"], "delegation.ldc");
    fireEvent.change(screen.getByTestId("delegation-file-input"), {
      target: { files: [file] },
    });
    await waitFor(() =>
      expect(screen.getByTestId("airgap-message")).toHaveTextContent("ldc-e2e-0001"),
    );
  });

  it("streams pasted Fountain frames one by one and shows received / k progress", async () => {
    const answers: FountainFrameResponse[] = [
      { complete: false, recovered: 1, needed: 3, license: license({ fountain: { recovered: 1, needed: 3 } }) },
      { complete: false, recovered: 2, needed: 3, license: license({ fountain: { recovered: 2, needed: 3 } }) },
      { complete: true, recovered: 3, needed: 3, license: VALID },
    ];
    const submitFountainFrame = vi.fn(async (frame: string) => {
      const next = answers.shift();
      if (!next) throw new Error(`unexpected frame ${frame}`);
      return next;
    });
    const api = makeApi({ submitFountainFrame });
    const { onLicenseChange } = renderPanel(api);

    fireEvent.change(screen.getByTestId("fountain-frames-input"), {
      target: { value: "ZTKF1:A:1/3:x\n\n ZTKF1:A:2/3:y \nZTKF1:A:3/3:z\nZTKF1:A:4/3:w" },
    });
    fireEvent.click(screen.getByTestId("fountain-ingest-btn"));

    await waitFor(() =>
      expect(screen.getByTestId("fountain-progress")).toHaveTextContent("3 / 3"),
    );
    expect(submitFountainFrame.mock.calls.map((c) => c[0])).toEqual([
      "ZTKF1:A:1/3:x",
      "ZTKF1:A:2/3:y",
      "ZTKF1:A:3/3:z",
    ]);
    expect(onLicenseChange).toHaveBeenLastCalledWith(VALID);
    expect(screen.getByTestId("airgap-message")).toHaveTextContent("activated");
  });

  it("reports a frame from another transfer and keeps the High-Legibility guidance visible", async () => {
    const api = makeApi({
      submitFountainFrame: vi.fn(async () => {
        throw new EdgeApiError(409, "conflict", "frame belongs to another transfer");
      }),
    });
    renderPanel(api);
    fireEvent.change(screen.getByTestId("fountain-frames-input"), {
      target: { value: "ZTKF1:B:1/3:x" },
    });
    fireEvent.click(screen.getByTestId("fountain-ingest-btn"));
    await waitFor(() =>
      expect(screen.getByTestId("airgap-error")).toHaveTextContent("another transfer"),
    );
    expect(screen.getByTestId("high-legibility-guidance")).toHaveTextContent(
      "High-Legibility",
    );
  });

  it("resets a partial Fountain reception", async () => {
    const api = makeApi();
    renderPanel(api, license({ fountain: { recovered: 1, needed: 3 } }));
    expect(screen.getByTestId("fountain-progress")).toHaveTextContent("1 / 3");
    fireEvent.click(screen.getByRole("button", { name: /reset reception/i }));
    await waitFor(() => expect(api.resetFountain).toHaveBeenCalled());
    await waitFor(() =>
      expect(screen.getByTestId("fountain-progress")).toHaveTextContent("0 / 3"),
    );
  });

  it("exports a .zdiag archive in one click", async () => {
    const api = makeApi();
    const { onDownload } = renderPanel(api);
    fireEvent.click(screen.getByTestId("zdiag-export-btn"));
    await waitFor(() =>
      expect(onDownload).toHaveBeenCalledWith(expect.any(Blob), "flight-recorder.zdiag"),
    );
  });

  it("explains a missing AirGapDiagnostics entitlement on .zdiag export", async () => {
    const api = makeApi({
      exportZdiag: vi.fn(async () => {
        throw new EdgeApiError(403, "forbidden", "AirGapDiagnostics is not licensed");
      }),
    });
    renderPanel(api);
    fireEvent.click(screen.getByTestId("zdiag-export-btn"));
    await waitFor(() =>
      expect(screen.getByTestId("airgap-error")).toHaveTextContent("not licensed"),
    );
  });

  it("previews a .zfix as a visual diff and applies it only after digest confirmation", async () => {
    const api = makeApi();
    renderPanel(api, VALID);
    const file = new File(["zfix"], "retune.zfix");
    fireEvent.change(screen.getByTestId("zfix-file-input"), { target: { files: [file] } });

    const diff = await screen.findByTestId("zfix-diff");
    expect(diff).toHaveTextContent("printer_endpoint/prn-1");
    expect(diff).toHaveTextContent("dpi");
    expect(screen.getByTestId("zfix-before-0")).toHaveTextContent("203");
    expect(screen.getByTestId("zfix-after-0")).toHaveTextContent("300");
    expect(screen.getByTestId("zfix-digest")).toHaveTextContent("ab12cd34");

    const apply = screen.getByTestId("zfix-apply-btn");
    expect(apply).toBeDisabled();
    fireEvent.change(screen.getByTestId("zfix-digest-confirm"), {
      target: { value: "deadbeef" },
    });
    expect(apply).toBeDisabled();
    fireEvent.change(screen.getByTestId("zfix-digest-confirm"), {
      target: { value: "AB12CD34" },
    });
    expect(apply).toBeEnabled();

    await act(async () => {
      fireEvent.click(apply);
    });
    expect(api.applyZfix).toHaveBeenCalledWith(file, "tok-1");
    expect(screen.getByTestId("airgap-message")).toHaveTextContent("ledger #42");
    expect(screen.queryByTestId("zfix-diff")).not.toBeInTheDocument();
  });

  it("cancels a .zfix preview without applying it", async () => {
    const api = makeApi();
    renderPanel(api, VALID);
    fireEvent.change(screen.getByTestId("zfix-file-input"), {
      target: { files: [new File(["zfix"], "retune.zfix")] },
    });
    await screen.findByTestId("zfix-diff");
    fireEvent.click(screen.getByRole("button", { name: /discard/i }));
    expect(screen.queryByTestId("zfix-diff")).not.toBeInTheDocument();
    expect(api.applyZfix).not.toHaveBeenCalled();
  });
});

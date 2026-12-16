import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { StationFountainFrameResponse, StationLicenseView } from "../api.js";
import { LicenseActivationPanel } from "./LicenseActivationPanel.js";

const COMMUNITY: StationLicenseView = {
  status: "community",
  license_id: null,
  hardware_fingerprint: "NODE-ABCD-0001",
  fountain: null,
};

function frame(seq: number): string {
  return `ZTKF1:08CE561D:${seq}/3:4931:AB CD-${seq}`;
}

function pending(recovered: number): StationFountainFrameResponse {
  return { complete: false, recovered, needed: 3, license: COMMUNITY };
}

const ACTIVATED: StationFountainFrameResponse = {
  complete: true,
  recovered: 3,
  needed: 3,
  license: { ...COMMUNITY, status: "valid", license_id: "lic-e2e-001" },
};

function scan(payload: string, clock: { now: number }) {
  for (const ch of payload) {
    clock.now += 5;
    window.dispatchEvent(new KeyboardEvent("keydown", { key: ch, bubbles: true }));
  }
  clock.now += 5;
  window.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
}

describe("LicenseActivationPanel", () => {
  it("ingests scanned Fountain frames and reports received / k until activation", async () => {
    const answers = [pending(1), pending(2), ACTIVATED];
    const submitFrame = vi.fn(async (value: string) => {
      const next = answers.shift();
      if (!next) throw new Error(`unexpected frame ${value}`);
      return next;
    });
    const onActivated = vi.fn();
    const clock = { now: 1_000 };

    render(
      <LicenseActivationPanel
        license={COMMUNITY}
        submitFrame={submitFrame}
        onActivated={onActivated}
        onClose={() => undefined}
        now={() => clock.now}
      />,
    );

    expect(screen.getByTestId("station-fountain-progress")).toHaveTextContent("0 / ?");
    expect(screen.getByTestId("station-node-fingerprint")).toHaveTextContent("NODE-ABCD-0001");

    await act(async () => scan(frame(1), clock));
    expect(await screen.findByText("1 / 3")).toBeInTheDocument();

    await act(async () => scan("not-a-frame", clock));
    expect(submitFrame).toHaveBeenCalledTimes(1);

    await act(async () => scan(frame(2), clock));
    await act(async () => scan(frame(3), clock));

    expect(await screen.findByText(/Node activated: license lic-e2e-001/)).toBeInTheDocument();
    expect(submitFrame.mock.calls.map((call) => call[0])).toEqual([frame(1), frame(2), frame(3)]);
    expect(onActivated).toHaveBeenCalledWith(ACTIVATED.license);
  });

  it("accepts pasted frames as a manual fallback, one per line", async () => {
    const user = userEvent.setup();
    const answers = [pending(1), pending(2), ACTIVATED];
    const submitFrame = vi.fn(async (value: string) => {
      const next = answers.shift();
      if (!next) throw new Error(`unexpected frame ${value}`);
      return next;
    });

    render(
      <LicenseActivationPanel
        license={COMMUNITY}
        submitFrame={submitFrame}
        onActivated={() => undefined}
        onClose={() => undefined}
      />,
    );

    const textarea = screen.getByTestId("station-fountain-paste");
    await user.click(textarea);
    await user.paste(`${frame(1)}\n\n${frame(2)}\r\n${frame(3)}\n`);
    await user.click(screen.getByRole("button", { name: /Submit frames/i }));

    expect(await screen.findByText(/Node activated: license lic-e2e-001/)).toBeInTheDocument();
    expect(submitFrame.mock.calls.map((call) => call[0])).toEqual([frame(1), frame(2), frame(3)]);
  });

  it("surfaces a rejected frame without losing progress", async () => {
    const user = userEvent.setup();
    const submitFrame = vi
      .fn<(value: string) => Promise<StationFountainFrameResponse>>()
      .mockResolvedValueOnce(pending(1))
      .mockRejectedValueOnce(new Error("frame belongs to another session"));

    render(
      <LicenseActivationPanel
        license={COMMUNITY}
        submitFrame={submitFrame}
        onActivated={() => undefined}
        onClose={() => undefined}
      />,
    );

    await user.click(screen.getByTestId("station-fountain-paste"));
    await user.paste(`${frame(1)}\nZTKF1:FFFFFFFF:1/3:4931:XX`);
    await user.click(screen.getByRole("button", { name: /Submit frames/i }));

    expect(await screen.findByRole("alert")).toHaveTextContent("frame belongs to another session");
    expect(screen.getByTestId("station-fountain-progress")).toHaveTextContent("1 / 3");
  });
});

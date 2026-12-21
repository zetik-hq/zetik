import net from "node:net";
import type { Page } from "@playwright/test";

/**
 * Types a keyboard-wedge scan as one in-page burst.
 *
 * The Station HID hook frames a scan by an 80 ms inter-key gap. `page.keyboard.type`
 * pays a CDP round trip per key, which a loaded machine stretched past 80 ms, so
 * the burst split and Match & Verify never reached "Armed". Dispatching every key
 * inside one `evaluate` keeps the burst atomic, as a real scanner delivers it.
 */
export async function scanHidBurst(page: Page, payload: string): Promise<void> {
  await page.evaluate((text) => {
    if (document.activeElement instanceof HTMLElement) {
      document.activeElement.blur();
    }
    for (const key of [...text, "Enter"]) {
      window.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true }));
    }
  }, payload);
}

/**
 * Deterministic loopback TCP Mettler Toledo SICS industrial scale emulator.
 * Responds to `SI\r\n` polls with the currently configured SICS weight frame,
 * and acknowledges `T\r\n` (Tare) and `Z\r\n` (Zero) commands.
 */
export class LoopbackSicsScale {
  private readonly server: net.Server;
  private readonly sockets = new Set<net.Socket>();
  private currentFrame = "S S        0.0 g\r\n";
  public port = 0;

  constructor() {
    this.server = net.createServer((socket) => {
      this.sockets.add(socket);
      let buffer = "";
      socket.on("data", (chunk) => {
        buffer += chunk.toString("ascii");
        let newlineIdx = buffer.indexOf("\n");
        while (newlineIdx !== -1) {
          const cmd = buffer.slice(0, newlineIdx).trim();
          buffer = buffer.slice(newlineIdx + 1);
          if (cmd === "SI" || cmd === "S") {
            socket.write(this.currentFrame);
          } else if (cmd === "T") {
            this.currentFrame = "S S        0.0 g\r\n";
            socket.write("T S        0.0 g\r\n");
          } else if (cmd === "Z") {
            this.currentFrame = "S S        0.0 g\r\n";
            socket.write("Z A\r\n");
          }
          newlineIdx = buffer.indexOf("\n");
        }
      });
      socket.on("close", () => {
        this.sockets.delete(socket);
      });
      socket.on("error", () => {
        this.sockets.delete(socket);
      });
    });
  }

  setFrame(frame: string): void {
    this.currentFrame = frame.endsWith("\r\n") ? frame : `${frame}\r\n`;
  }

  async start(): Promise<number> {
    return new Promise((resolve, reject) => {
      this.server.once("error", reject);
      this.server.listen(0, "127.0.0.1", () => {
        const addr = this.server.address();
        if (!addr || typeof addr === "string") {
          reject(new Error("Failed to bind loopback SICS scale"));
          return;
        }
        this.port = addr.port;
        resolve(addr.port);
      });
    });
  }

  async close(): Promise<void> {
    for (const socket of this.sockets) {
      socket.destroy();
    }
    this.sockets.clear();
    return new Promise((resolve) => {
      this.server.close(() => resolve());
    });
  }
}

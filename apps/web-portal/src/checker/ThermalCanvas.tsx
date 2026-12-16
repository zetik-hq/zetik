import { useEffect, useRef } from "react";
import type { PreviewFrameResult } from "@zetik/wasm-client";

export interface ThermalCanvasProps {
  frame: PreviewFrameResult;
  testId?: string;
  className?: string;
}

/** Renders a Wasm 1-bit thermal RGBA buffer onto a Paper White pixelated canvas. */
export function ThermalCanvas({ frame, testId, className }: ThermalCanvasProps) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) {
      return;
    }
    canvas.width = frame.widthDots;
    canvas.height = frame.heightDots;
    const ctx = canvas.getContext("2d");
    if (!ctx) {
      return;
    }
    const imageData = ctx.createImageData(frame.widthDots, frame.heightDots);
    imageData.data.set(frame.rgba);
    ctx.putImageData(imageData, 0, 0);
  }, [frame]);

  return (
    <canvas
      ref={canvasRef}
      data-testid={testId}
      className={
        className ??
        "antigravity-canvas-paper max-h-[220px] max-w-full rounded-[var(--radius-control)] border border-[var(--border-strong)]"
      }
      style={{ imageRendering: "pixelated" }}
    />
  );
}

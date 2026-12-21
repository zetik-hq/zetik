import { ImageOff, ScanBarcode, X } from "lucide-react";
import { type FormEvent, useState } from "react";
import type { StationProductRecord, StationWorkOrderView } from "../api.js";

export interface WorkOrderPickerModalProps {
  workOrders: StationWorkOrderView[];
  products: StationProductRecord[];
  activeWorkOrderId: string | null;
  onSelectByOf: (ofNumber: string) => Promise<void>;
  onSelectByProduct: (productId: string) => Promise<void>;
  onSelectByWorkOrder: (workOrderId: string) => Promise<void>;
  onClose: () => void;
  busy: boolean;
}

export function WorkOrderPickerModal({
  workOrders,
  products,
  activeWorkOrderId,
  onSelectByOf,
  onSelectByProduct,
  onSelectByWorkOrder,
  onClose,
  busy,
}: WorkOrderPickerModalProps) {
  const [ofScan, setOfScan] = useState("");

  const handleScanSubmit = (event: FormEvent) => {
    event.preventDefault();
    const trimmed = ofScan.trim();
    if (!trimmed || busy) {
      return;
    }
    void onSelectByOf(trimmed).then(() => {
      setOfScan("");
      onClose();
    });
  };

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label="Select Work Order or Product"
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/80 p-6"
    >
      <div className="station-card flex max-h-[90vh] w-full max-w-5xl flex-col gap-5 overflow-hidden p-6">
        <div className="flex items-center justify-between gap-4 border-b border-[var(--border-subtle)] pb-4">
          <div>
            <h2 className="text-xl font-bold text-[var(--text-primary)]">Select Work Order (OF) or Product</h2>
            <p className="text-sm text-[var(--text-muted)]">
              Scan an OF barcode or tap a product card with its reference photograph.
            </p>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label="Close selector"
            className="station-btn-touch flex items-center justify-center border border-[var(--border-strong)] bg-[var(--surface-0)] px-5 text-[var(--text-primary)]"
          >
            <X className="h-6 w-6" aria-hidden="true" />
          </button>
        </div>

        <form onSubmit={handleScanSubmit} className="flex gap-3">
          <div className="relative flex-1">
            <ScanBarcode
              className="pointer-events-none absolute top-1/2 left-4 h-6 w-6 -translate-y-1/2 text-[var(--color-thermal-orange)]"
              aria-hidden="true"
            />
            <input
              type="text"
              autoFocus
              value={ofScan}
              onChange={(e) => setOfScan(e.target.value)}
              placeholder="Scan OF barcode (e.g. OF-2026-1001)..."
              aria-label="Scan OF barcode"
              className="station-well min-h-[64px] w-full pr-4 pl-14 font-mono text-lg text-[var(--text-primary)] placeholder-[var(--text-muted)]"
            />
          </div>
          <button
            type="submit"
            disabled={busy || ofScan.trim().length === 0}
            className="station-btn-primary px-8 text-base uppercase"
          >
            Load OF
          </button>
        </form>

        <div className="flex-1 space-y-6 overflow-y-auto pr-1">
          {workOrders.length > 0 && (
            <div className="space-y-2">
              <h3 className="text-xs font-bold tracking-wider text-[var(--text-muted)] uppercase">
                Active Work Orders
              </h3>
              <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
                {workOrders.map((wo) => (
                  <button
                    key={wo.id}
                    type="button"
                    disabled={busy}
                    onClick={() => {
                      void onSelectByWorkOrder(wo.id).then(onClose);
                    }}
                    className={`station-btn-touch flex items-center gap-4 border p-4 text-left ${
                      wo.id === activeWorkOrderId
                        ? "border-2 border-[var(--color-thermal-orange)] bg-[var(--color-thermal-orange)]/10"
                        : "border-[var(--border-subtle)] bg-[var(--surface-0)] hover:border-[var(--color-thermal-orange)]"
                    }`}
                  >
                    {wo.product.photo_url ? (
                      <img
                        src={wo.product.photo_url}
                        alt={wo.product.name}
                        className="h-16 w-16 shrink-0 rounded-[6px] border border-[var(--border-subtle)] object-cover"
                      />
                    ) : (
                      <div className="flex h-16 w-16 shrink-0 items-center justify-center rounded-[6px] border border-[var(--border-subtle)] bg-[var(--surface-1)] text-[var(--text-muted)]">
                        <ImageOff className="h-6 w-6" aria-hidden="true" />
                      </div>
                    )}
                    <div className="min-w-0 flex-1">
                      <div className="truncate text-base font-bold text-[var(--text-primary)]">
                        {wo.product.name}
                      </div>
                      <div className="mt-1 flex flex-wrap gap-3 font-mono text-xs text-[var(--text-secondary)]">
                        <span>{wo.of_number}</span>
                        <span>LOT {wo.locked_lot}</span>
                        <span>
                          {wo.printed_quantity}/{wo.target_quantity}
                        </span>
                      </div>
                    </div>
                  </button>
                ))}
              </div>
            </div>
          )}

          {products.length > 0 && (
            <div className="space-y-2">
              <h3 className="text-xs font-bold tracking-wider text-[var(--text-muted)] uppercase">
                Visual Product Grid
              </h3>
              <div className="grid grid-cols-2 gap-3 md:grid-cols-3">
                {products.map((product) => (
                  <button
                    key={product.id}
                    type="button"
                    disabled={busy}
                    onClick={() => {
                      void onSelectByProduct(product.id).then(onClose);
                    }}
                    className="station-btn-touch flex flex-col gap-3 border border-[var(--border-subtle)] bg-[var(--surface-0)] p-4 text-left hover:border-[var(--color-thermal-orange)]"
                  >
                    {product.photo_url ? (
                      <img
                        src={product.photo_url}
                        alt={product.name}
                        className="h-28 w-full rounded-[6px] border border-[var(--border-subtle)] object-cover"
                      />
                    ) : (
                      <div className="flex h-28 w-full items-center justify-center rounded-[6px] border border-[var(--border-subtle)] bg-[var(--surface-1)] text-[var(--text-muted)]">
                        <ImageOff className="h-8 w-8" aria-hidden="true" />
                      </div>
                    )}
                    <div>
                      <div className="text-sm font-bold text-[var(--text-primary)]">{product.name}</div>
                      <div className="font-mono text-xs text-[var(--text-muted)]">{product.sku}</div>
                    </div>
                  </button>
                ))}
              </div>
            </div>
          )}
        </div>
      </div>
    </div>
  );
}

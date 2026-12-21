import { useState, type FormEvent } from "react";
import { Pencil, Trash2 } from "lucide-react";
import { Badge, Button, SurfaceCard } from "@zetik/ui";
import type {
  StationProductRecord,
  StationWorkOrderStatus,
  StationWorkOrderView,
  UpsertStationWorkOrderInput,
} from "../types.js";

export interface WorkOrdersSectionProps {
  workOrders: StationWorkOrderView[];
  products: StationProductRecord[];
  onCreate: (input: UpsertStationWorkOrderInput) => Promise<StationWorkOrderView>;
  onUpdate: (
    id: string,
    input: UpsertStationWorkOrderInput,
  ) => Promise<StationWorkOrderView>;
  onDelete: (id: string) => Promise<void>;
}

interface WorkOrderFormState {
  ofNumber: string;
  productId: string;
  lockedLot: string;
  targetQuantity: string;
  status: StationWorkOrderStatus;
}

const WORK_ORDER_STATUSES: StationWorkOrderStatus[] = [
  "ACTIVE",
  "QUEUED",
  "COMPLETED",
  "CANCELLED",
];

function createInitialForm(products: StationProductRecord[]): WorkOrderFormState {
  return {
    ofNumber: "",
    productId: products[0]?.id ?? "",
    lockedLot: "",
    targetQuantity: "100",
    status: "ACTIVE",
  };
}

function statusBadgeVariant(
  status: StationWorkOrderStatus,
): "optical" | "amber" | "safety" | "neutral" {
  switch (status) {
    case "ACTIVE":
      return "optical";
    case "QUEUED":
      return "amber";
    case "CANCELLED":
      return "safety";
    case "COMPLETED":
      return "neutral";
  }
}

export function WorkOrdersSection({
  workOrders,
  products,
  onCreate,
  onUpdate,
  onDelete,
}: WorkOrdersSectionProps) {
  const [editingId, setEditingId] = useState<string | null>(null);
  const [form, setForm] = useState<WorkOrderFormState>(() =>
    createInitialForm(products),
  );
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const resetForm = () => {
    setEditingId(null);
    setForm(createInitialForm(products));
    setError(null);
  };

  const handleEdit = (wo: StationWorkOrderView) => {
    setEditingId(wo.id);
    setForm({
      ofNumber: wo.of_number,
      productId: wo.product_id,
      lockedLot: wo.locked_lot,
      targetQuantity: String(wo.target_quantity),
      status: wo.status,
    });
    setError(null);
  };

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    setError(null);

    const ofNumber = form.ofNumber.trim();
    const productId = form.productId || products[0]?.id || "";
    const lockedLot = form.lockedLot.trim();
    const targetQuantity = Number.parseInt(form.targetQuantity.trim(), 10);

    if (!ofNumber || !productId || !lockedLot) {
      setError("OF number, product, and locked lot are required.");
      return;
    }
    if (!Number.isFinite(targetQuantity) || targetQuantity < 1) {
      setError("Target quantity must be at least 1.");
      return;
    }

    const payload: UpsertStationWorkOrderInput = {
      of_number: ofNumber,
      product_id: productId,
      locked_lot: lockedLot,
      target_quantity: targetQuantity,
      status: form.status,
    };

    setBusy(true);
    try {
      if (editingId) {
        await onUpdate(editingId, payload);
      } else {
        await onCreate(payload);
      }
      resetForm();
    } catch (err) {
      setError(err instanceof Error ? err.message : "Failed to save work order");
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="grid gap-5 lg:grid-cols-12">
      <SurfaceCard className="p-4 lg:col-span-5">
        <div className="mb-3 flex items-center justify-between">
          <div>
            <h3 className="text-sm font-semibold text-[var(--text-primary)]">
              {editingId ? "Edit Work Order (OF)" : "New Work Order (OF)"}
            </h3>
            <p className="text-xs text-[var(--text-muted)]">
              Lock lot number and target quantity for standalone or ERP-synced production runs.
            </p>
          </div>
          {editingId && (
            <Button type="button" size="sm" variant="ghost" onClick={resetForm}>
              Cancel
            </Button>
          )}
        </div>

        <form onSubmit={(e) => void handleSubmit(e)} className="space-y-3 text-xs">
          <div>
            <label
              htmlFor="wo-of-input"
              className="mb-1 block font-medium text-[var(--text-secondary)]"
            >
              OF Number
            </label>
            <input
              id="wo-of-input"
              data-testid="wo-of-input"
              type="text"
              value={form.ofNumber}
              onChange={(e) => setForm((p) => ({ ...p, ofNumber: e.target.value }))}
              placeholder="OF-2026-0099"
              className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 font-mono text-xs"
            />
          </div>

          <div>
            <label
              htmlFor="wo-product-select"
              className="mb-1 block font-medium text-[var(--text-secondary)]"
            >
              Product
            </label>
            <select
              id="wo-product-select"
              data-testid="wo-product-select"
              value={form.productId || products[0]?.id || ""}
              onChange={(e) =>
                setForm((p) => ({ ...p, productId: e.target.value }))
              }
              className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2 py-1.5 text-xs"
            >
              {products.length === 0 && (
                <option value="">Add a product first</option>
              )}
              {products.map((prod) => (
                <option key={prod.id} value={prod.id}>
                  {prod.name} ({prod.sku})
                </option>
              ))}
            </select>
          </div>

          <div className="grid grid-cols-2 gap-2.5">
            <div>
              <label
                htmlFor="wo-lot-input"
                className="mb-1 block font-medium text-[var(--text-secondary)]"
              >
                Locked Lot
              </label>
              <input
                id="wo-lot-input"
                data-testid="wo-lot-input"
                type="text"
                value={form.lockedLot}
                onChange={(e) =>
                  setForm((p) => ({ ...p, lockedLot: e.target.value }))
                }
                placeholder="LOT-DEC08-A"
                className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 font-mono text-xs"
              />
            </div>

            <div>
              <label
                htmlFor="wo-target-qty-input"
                className="mb-1 block font-medium text-[var(--text-secondary)]"
              >
                Target Quantity
              </label>
              <input
                id="wo-target-qty-input"
                data-testid="wo-target-qty-input"
                type="number"
                min={1}
                value={form.targetQuantity}
                onChange={(e) =>
                  setForm((p) => ({ ...p, targetQuantity: e.target.value }))
                }
                className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 font-mono text-xs"
              />
            </div>
          </div>

          <div>
            <label
              htmlFor="wo-status-select"
              className="mb-1 block font-medium text-[var(--text-secondary)]"
            >
              Status
            </label>
            <select
              id="wo-status-select"
              data-testid="wo-status-select"
              value={form.status}
              onChange={(e) =>
                setForm((p) => ({
                  ...p,
                  status: e.target.value as StationWorkOrderStatus,
                }))
              }
              className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2 py-1.5 font-mono text-xs"
            >
              {WORK_ORDER_STATUSES.map((s) => (
                <option key={s} value={s}>
                  {s}
                </option>
              ))}
            </select>
          </div>

          {error && (
            <div
              role="alert"
              className="rounded border border-[#ef4444]/40 bg-[#ef4444]/10 px-2.5 py-1.5 text-xs text-[var(--color-safety-red-text)]"
            >
              {error}
            </div>
          )}

          <Button
            type="submit"
            size="sm"
            disabled={busy || products.length === 0}
            data-testid="wo-save-btn"
            className="w-full"
          >
            {editingId ? "Update Work Order" : "Create Work Order"}
          </Button>
        </form>
      </SurfaceCard>

      <div className="space-y-3 lg:col-span-7">
        {workOrders.length === 0 ? (
          <SurfaceCard className="p-6 text-center text-xs text-[var(--text-muted)]">
            No Work Orders (OF) scheduled yet.
          </SurfaceCard>
        ) : (
          workOrders.map((wo) => (
            <SurfaceCard
              key={wo.id}
              data-testid={`wo-card-${wo.id}`}
              className="p-3.5"
            >
              <div className="flex flex-wrap items-start justify-between gap-3">
                <div>
                  <div className="flex flex-wrap items-center gap-2">
                    <h4 className="font-mono text-sm font-semibold text-[var(--text-primary)]">
                      {wo.of_number}
                    </h4>
                    <Badge variant={statusBadgeVariant(wo.status)}>
                      {wo.status}
                    </Badge>
                    <Badge variant="neutral">Lot: {wo.locked_lot}</Badge>
                  </div>
                  <div className="mt-1 flex flex-wrap gap-x-3 gap-y-1 text-xs text-[var(--text-secondary)]">
                    <span>
                      {wo.product?.name ?? wo.product_id}{" "}
                      {wo.product?.sku ? `(${wo.product.sku})` : ""}
                    </span>
                    <span className="font-mono text-[var(--text-muted)]">
                      Progress: {wo.printed_quantity} / {wo.target_quantity}
                    </span>
                  </div>
                </div>

                <div className="flex items-center gap-1.5">
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    data-testid={`wo-edit-${wo.id}`}
                    onClick={() => handleEdit(wo)}
                  >
                    <Pencil className="h-3.5 w-3.5" />
                  </Button>
                  <Button
                    type="button"
                    size="sm"
                    variant="ghost"
                    data-testid={`wo-delete-${wo.id}`}
                    onClick={() => void onDelete(wo.id)}
                  >
                    <Trash2 className="h-3.5 w-3.5 text-[var(--color-safety-red-text)]" />
                  </Button>
                </div>
              </div>
            </SurfaceCard>
          ))
        )}
      </div>
    </div>
  );
}

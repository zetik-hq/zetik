import { useState, type ChangeEvent, type FormEvent } from "react";
import { ImageIcon, Pencil, Trash2, Upload } from "lucide-react";
import { Badge, Button, SurfaceCard } from "@zetik/ui";
import type {
  StationProductRecord,
  UpsertStationProductInput,
} from "../types.js";
import { formatMilligrams, validateProductPhoto } from "./scanner.js";

export interface ProductsCatalogSectionProps {
  products: StationProductRecord[];
  onCreate: (input: UpsertStationProductInput) => Promise<StationProductRecord>;
  onUpdate: (
    id: string,
    input: UpsertStationProductInput,
  ) => Promise<StationProductRecord>;
  onDelete: (id: string) => Promise<void>;
}

interface ProductFormState {
  sku: string;
  gtin: string;
  name: string;
  minTargetMg: string;
  maxTargetMg: string;
  photoMime: string | null;
  photoBase64: string | null;
  photoFileName: string | null;
}

const EMPTY_FORM: ProductFormState = {
  sku: "",
  gtin: "",
  name: "",
  minTargetMg: "",
  maxTargetMg: "",
  photoMime: null,
  photoBase64: null,
  photoFileName: null,
};

function bytesToBase64(bytes: Uint8Array): string {
  let binary = "";
  const chunkSize = 0x8000;
  for (let i = 0; i < bytes.length; i += chunkSize) {
    const slice = bytes.subarray(i, i + chunkSize);
    binary += String.fromCharCode(...slice);
  }
  return btoa(binary);
}

async function readFileAsBase64(file: File): Promise<string> {
  if (typeof file.arrayBuffer === "function") {
    const buffer = await file.arrayBuffer();
    return bytesToBase64(new Uint8Array(buffer));
  }
  return new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onerror = () => reject(new Error("Failed to read photo file"));
    reader.onload = () => {
      const result = typeof reader.result === "string" ? reader.result : "";
      const commaIdx = result.indexOf(",");
      resolve(commaIdx >= 0 ? result.slice(commaIdx + 1) : result);
    };
    reader.readAsDataURL(file);
  });
}

function parseOptionalInt(raw: string): number | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;
  const parsed = Number.parseInt(trimmed, 10);
  return Number.isFinite(parsed) ? parsed : null;
}

export function ProductsCatalogSection({
  products,
  onCreate,
  onUpdate,
  onDelete,
}: ProductsCatalogSectionProps) {
  const [editingId, setEditingId] = useState<string | null>(null);
  const [form, setForm] = useState<ProductFormState>(EMPTY_FORM);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const resetForm = () => {
    setEditingId(null);
    setForm(EMPTY_FORM);
    setError(null);
  };

  const handleEdit = (product: StationProductRecord) => {
    setEditingId(product.id);
    setForm({
      sku: product.sku,
      gtin: product.gtin,
      name: product.name,
      minTargetMg:
        product.min_target_mg !== null ? String(product.min_target_mg) : "",
      maxTargetMg:
        product.max_target_mg !== null ? String(product.max_target_mg) : "",
      photoMime: null,
      photoBase64: null,
      photoFileName: product.photo_url ? "Existing Air-Gap photo" : null,
    });
    setError(null);
  };

  const handlePhotoChange = async (e: ChangeEvent<HTMLInputElement>) => {
    setError(null);
    const file = e.target.files?.[0];
    if (!file) return;

    const validation = validateProductPhoto(file);
    if (!validation.valid) {
      setError(validation.error);
      setForm((prev) => ({
        ...prev,
        photoMime: null,
        photoBase64: null,
        photoFileName: null,
      }));
      return;
    }

    try {
      const b64 = await readFileAsBase64(file);
      setForm((prev) => ({
        ...prev,
        photoMime: file.type.toLowerCase(),
        photoBase64: b64,
        photoFileName: `${file.name} (${Math.max(1, Math.ceil(file.size / 1024))} KB)`,
      }));
    } catch (err) {
      setError(err instanceof Error ? err.message : "Failed to encode photo");
    }
  };

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    setError(null);

    if (!form.sku.trim() || !form.name.trim()) {
      setError("SKU and product name are required.");
      return;
    }

    const minMg = parseOptionalInt(form.minTargetMg);
    const maxMg = parseOptionalInt(form.maxTargetMg);
    if (minMg !== null && maxMg !== null && minMg > maxMg) {
      setError("Minimum target weight cannot exceed maximum target weight.");
      return;
    }

    const payload: UpsertStationProductInput = {
      sku: form.sku.trim(),
      gtin: form.gtin.trim(),
      name: form.name.trim(),
      min_target_mg: minMg,
      max_target_mg: maxMg,
      ...(form.photoMime && form.photoBase64
        ? {
            photo_mime: form.photoMime,
            photo_base64: form.photoBase64,
          }
        : {}),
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
      setError(err instanceof Error ? err.message : "Failed to save product");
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
              {editingId ? "Edit Product" : "New Air-Gap Product"}
            </h3>
            <p className="text-xs text-[var(--text-muted)]">
              Local SKU catalog with integer-mg target bounds and bounded WebP/PNG reference photo.
            </p>
          </div>
          {editingId && (
            <Button type="button" size="sm" variant="ghost" onClick={resetForm}>
              Cancel
            </Button>
          )}
        </div>

        <form onSubmit={(e) => void handleSubmit(e)} className="space-y-3 text-xs">
          <div className="grid grid-cols-2 gap-2.5">
            <div>
              <label
                htmlFor="product-sku-input"
                className="mb-1 block font-medium text-[var(--text-secondary)]"
              >
                SKU
              </label>
              <input
                id="product-sku-input"
                data-testid="product-sku-input"
                type="text"
                value={form.sku}
                onChange={(e) => setForm((p) => ({ ...p, sku: e.target.value }))}
                placeholder="SALMON-400"
                className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 font-mono text-xs"
              />
            </div>

            <div>
              <label
                htmlFor="product-gtin-input"
                className="mb-1 block font-medium text-[var(--text-secondary)]"
              >
                GTIN-14 / EAN-13
              </label>
              <input
                id="product-gtin-input"
                data-testid="product-gtin-input"
                type="text"
                value={form.gtin}
                onChange={(e) => setForm((p) => ({ ...p, gtin: e.target.value }))}
                placeholder="03456789012345"
                className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 font-mono text-xs"
              />
            </div>
          </div>

          <div>
            <label
              htmlFor="product-name-input"
              className="mb-1 block font-medium text-[var(--text-secondary)]"
            >
              Product Name
            </label>
            <input
              id="product-name-input"
              data-testid="product-name-input"
              type="text"
              value={form.name}
              onChange={(e) => setForm((p) => ({ ...p, name: e.target.value }))}
              placeholder="Atlantic Salmon Fillet 400g"
              className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-xs"
            />
          </div>

          <div className="grid grid-cols-2 gap-2.5">
            <div>
              <label
                htmlFor="product-min-weight-input"
                className="mb-1 block font-medium text-[var(--text-secondary)]"
              >
                Min Target Weight (mg)
              </label>
              <input
                id="product-min-weight-input"
                data-testid="product-min-weight-input"
                type="number"
                min={0}
                value={form.minTargetMg}
                onChange={(e) =>
                  setForm((p) => ({ ...p, minTargetMg: e.target.value }))
                }
                placeholder="380000"
                className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 font-mono text-xs"
              />
            </div>
            <div>
              <label
                htmlFor="product-max-weight-input"
                className="mb-1 block font-medium text-[var(--text-secondary)]"
              >
                Max Target Weight (mg)
              </label>
              <input
                id="product-max-weight-input"
                data-testid="product-max-weight-input"
                type="number"
                min={0}
                value={form.maxTargetMg}
                onChange={(e) =>
                  setForm((p) => ({ ...p, maxTargetMg: e.target.value }))
                }
                placeholder="420000"
                className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 font-mono text-xs"
              />
            </div>
          </div>

          <div className="rounded-[var(--radius-inner)] border border-dashed border-[var(--border-strong)] bg-[var(--surface-0)] p-3">
            <label
              htmlFor="product-photo-input"
              className="flex cursor-pointer items-center gap-2 font-medium text-[var(--text-secondary)]"
            >
              <Upload className="h-4 w-4 text-[var(--color-thermal-orange-text)]" />
              <span>Reference Photo (WebP / PNG, max 512 KB)</span>
            </label>
            <input
              id="product-photo-input"
              data-testid="product-photo-input"
              type="file"
              accept="image/webp,image/png"
              onChange={(e) => void handlePhotoChange(e)}
              className="mt-2 block w-full text-xs text-[var(--text-muted)] file:mr-2 file:rounded file:border-0 file:bg-[var(--surface-2)] file:px-2.5 file:py-1 file:text-xs file:font-medium file:text-[var(--text-primary)]"
            />
            {form.photoFileName && (
              <div
                data-testid="product-photo-status"
                className="mt-1.5 font-mono text-[11px] text-[var(--color-optical-text)]"
              >
                Ready: {form.photoFileName}
              </div>
            )}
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
            disabled={busy}
            data-testid="product-save-btn"
            className="w-full"
          >
            {editingId ? "Update Product" : "Add Product"}
          </Button>
        </form>
      </SurfaceCard>

      <div className="space-y-3 lg:col-span-7">
        {products.length === 0 ? (
          <SurfaceCard className="p-6 text-center text-xs text-[var(--text-muted)]">
            No products in the local Air-Gap catalog yet.
          </SurfaceCard>
        ) : (
          products.map((product) => (
            <SurfaceCard
              key={product.id}
              data-testid={`product-card-${product.id}`}
              className="p-3.5"
            >
              <div className="flex items-start justify-between gap-3">
                <div className="flex items-start gap-3">
                  {product.photo_url ? (
                    <img
                      src={product.photo_url}
                      alt={product.name}
                      className="h-12 w-12 rounded-[var(--radius-control)] border border-[var(--border-subtle)] object-cover"
                    />
                  ) : (
                    <div className="flex h-12 w-12 items-center justify-center rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] text-[var(--text-muted)]">
                      <ImageIcon className="h-5 w-5" />
                    </div>
                  )}
                  <div>
                    <div className="flex flex-wrap items-center gap-2">
                      <h4 className="text-sm font-semibold text-[var(--text-primary)]">
                        {product.name}
                      </h4>
                      <Badge variant="neutral">{product.sku}</Badge>
                      {product.photo_mime && (
                        <Badge variant="optical">{product.photo_mime}</Badge>
                      )}
                    </div>
                    <div className="mt-1 flex flex-wrap gap-x-3 gap-y-1 font-mono text-[11px] text-[var(--text-muted)]">
                      {product.gtin && <span>GTIN: {product.gtin}</span>}
                      {(product.min_target_mg !== null ||
                        product.max_target_mg !== null) && (
                        <span>
                          Target:{" "}
                          {product.min_target_mg !== null
                            ? formatMilligrams(product.min_target_mg)
                            : "—"}
                          {" .. "}
                          {product.max_target_mg !== null
                            ? formatMilligrams(product.max_target_mg)
                            : "—"}
                        </span>
                      )}
                    </div>
                  </div>
                </div>

                <div className="flex items-center gap-1.5">
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    data-testid={`product-edit-${product.id}`}
                    onClick={() => handleEdit(product)}
                  >
                    <Pencil className="h-3.5 w-3.5" />
                  </Button>
                  <Button
                    type="button"
                    size="sm"
                    variant="ghost"
                    data-testid={`product-delete-${product.id}`}
                    onClick={() => void onDelete(product.id)}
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

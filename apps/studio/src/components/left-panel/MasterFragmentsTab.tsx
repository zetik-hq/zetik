import { useState } from "react";
import { Eye, Lock, Plus, Unlock } from "lucide-react";
import { Badge, Button, useI18n } from "@zetik/ui";
import { STUDIO_DICTIONARY } from "../../i18n/studio-dictionary.js";
import { formatUmAsMm } from "../../lib/geometry.js";
import {
  createMasterFragment,
  insertFragmentIntoDocument,
  type MasterFragmentRecord,
} from "../../lib/master-fragments.js";
import { useStudioStore, useStudioStoreApi } from "../../store/StudioStoreProvider.js";

/** Master Fragments library: author, lock/unlock, inspect, and insert reusable IR fragments. */
export function MasterFragmentsTab() {
  const { t } = useI18n(STUDIO_DICTIONARY);
  const storeApi = useStudioStoreApi();
  const activeFragments = useStudioStore((s) => s.document.fragments ?? []);
  const fragments = useStudioStore((s) => s.masterFragments);

  const [inspectedId, setInspectedId] = useState<string | null>(null);
  const [showCreateForm, setShowCreateForm] = useState(false);

  const [name, setName] = useState("");
  const [alias, setAlias] = useState("");
  const [widthMm, setWidthMm] = useState("45");
  const [heightMm, setHeightMm] = useState("14");
  const [textContent, setTextContent] = useState("");

  const inspected = fragments.find((f) => f.id === inspectedId) ?? null;

  const handleCreate = (event: React.FormEvent) => {
    event.preventDefault();
    if (!name.trim()) {
      return;
    }
    const nextName = name;
    const nextAlias = alias || name;
    const nextWidthMm = Math.max(4, Number.parseFloat(widthMm) || 40);
    const nextHeightMm = Math.max(4, Number.parseFloat(heightMm) || 12);
    const nextText = textContent || name;
    setName("");
    setAlias("");
    setTextContent("");
    setShowCreateForm(false);

    void createMasterFragment({
      name: nextName,
      alias: nextAlias,
      widthMm: nextWidthMm,
      heightMm: nextHeightMm,
      text: nextText,
      locked: false,
    }).then((created) => {
      storeApi.getState().upsertMasterFragment(created);
    });
  };

  const handleToggleLock = (fragmentId: string) => {
    storeApi.getState().toggleMasterFragmentLock(fragmentId);
  };

  const handleInsert = (fragment: MasterFragmentRecord) => {
    const state = storeApi.getState();
    const result = insertFragmentIntoDocument(state.document, fragment);
    state.setDocument(result.nextDocument);
    if (fragment.locked) {
      state.setLockedFragmentAliases([...state.lockedFragmentAliases, result.inclusion.alias]);
    }
    state.selectLayers(result.insertedLayerIds);
  };

  return (
    <div className="flex flex-1 flex-col gap-3 overflow-y-auto p-3">
      <div className="flex items-center justify-between">
        <div className="flex items-center gap-1.5">
          <span className="text-xs font-semibold text-[var(--text-primary)]">
            {t("fragmentsHeading")}
          </span>
          <Badge variant="neutral">{fragments.length}</Badge>
        </div>
        <Button
          type="button"
          size="sm"
          variant="secondary"
          data-testid="fragment-new-toggle"
          onClick={() => setShowCreateForm((v) => !v)}
          className="h-6 gap-1 px-2 text-[11px]"
        >
          <Plus className="h-3 w-3" strokeWidth={1.75} />
          {showCreateForm ? t("fragmentsCancel") : t("fragmentsNew")}
        </Button>
      </div>

      {showCreateForm && (
        <form
          onSubmit={handleCreate}
          className="flex flex-col gap-2 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] p-2.5 text-xs"
        >
          <label className="flex flex-col gap-1">
            <span className="text-[11px] text-[var(--text-muted)]">{t("fragmentsNameLabel")}</span>
            <input
              type="text"
              required
              value={name}
              onChange={(e) => setName(e.target.value)}
              className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 py-1 text-xs"
            />
          </label>
          <label className="flex flex-col gap-1">
            <span className="text-[11px] text-[var(--text-muted)]">{t("fragmentsAliasLabel")}</span>
            <input
              type="text"
              value={alias}
              onChange={(e) => setAlias(e.target.value)}
              className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 py-1 font-mono text-xs"
            />
          </label>
          <div className="grid grid-cols-2 gap-2">
            <label className="flex flex-col gap-1">
              <span className="text-[11px] text-[var(--text-muted)]">
                {t("fragmentsWidthLabel")}
              </span>
              <input
                type="number"
                min={4}
                step={1}
                value={widthMm}
                onChange={(e) => setWidthMm(e.target.value)}
                className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 py-1 font-mono text-xs"
              />
            </label>
            <label className="flex flex-col gap-1">
              <span className="text-[11px] text-[var(--text-muted)]">
                {t("fragmentsHeightLabel")}
              </span>
              <input
                type="number"
                min={4}
                step={1}
                value={heightMm}
                onChange={(e) => setHeightMm(e.target.value)}
                className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 py-1 font-mono text-xs"
              />
            </label>
          </div>
          <label className="flex flex-col gap-1">
            <span className="text-[11px] text-[var(--text-muted)]">{t("fragmentsTextLabel")}</span>
            <input
              type="text"
              value={textContent}
              onChange={(e) => setTextContent(e.target.value)}
              className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 py-1 text-xs"
            />
          </label>
          <Button
            type="submit"
            size="sm"
            variant="primary"
            data-testid="fragment-create-submit"
            className="h-7 text-xs"
          >
            {t("fragmentsCreate")}
          </Button>
        </form>
      )}

      <p className="font-mono text-[10px] text-[var(--text-muted)]">
        {t("fragmentsInclusionsCount", { count: activeFragments.length })}
      </p>

      <ul className="flex flex-col gap-2" role="list">
        {fragments.map((fragment) => (
          <li
            key={fragment.id}
            data-testid={`master-fragment-${fragment.alias}`}
            className="flex flex-col gap-1.5 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] p-2.5"
          >
            <div className="flex items-center justify-between gap-1">
              <div className="min-w-0">
                <div className="truncate text-xs font-semibold text-[var(--text-primary)]">
                  {fragment.name}
                </div>
                <div className="font-mono text-[10px] text-[var(--text-muted)]">
                  {fragment.alias} · {formatUmAsMm(fragment.width_um)} ×{" "}
                  {formatUmAsMm(fragment.height_um)} mm
                </div>
              </div>
              <Badge variant={fragment.locked ? "amber" : "neutral"}>
                {fragment.locked ? t("fragmentsLocked") : t("fragmentsUnlocked")}
              </Badge>
            </div>

            <div className="flex items-center gap-1">
              <Button
                type="button"
                size="sm"
                variant="secondary"
                data-testid={`fragment-insert-${fragment.alias}`}
                onClick={() => handleInsert(fragment)}
                className="h-6 flex-1 px-2 text-[11px]"
              >
                {t("fragmentsInsert")}
              </Button>
              <Button
                type="button"
                size="sm"
                variant="ghost"
                data-testid={`fragment-lock-${fragment.alias}`}
                aria-pressed={fragment.locked}
                aria-label={fragment.locked ? t("fragmentsLocked") : t("fragmentsUnlocked")}
                onClick={() => handleToggleLock(fragment.id)}
                className="h-6 w-6 p-0"
              >
                {fragment.locked ? (
                  <Lock className="h-3.5 w-3.5" strokeWidth={1.75} />
                ) : (
                  <Unlock className="h-3.5 w-3.5" strokeWidth={1.75} />
                )}
              </Button>
              <Button
                type="button"
                size="sm"
                variant="ghost"
                data-testid={`fragment-inspect-${fragment.alias}`}
                aria-label={t("fragmentsInspect")}
                onClick={() =>
                  setInspectedId((current) => (current === fragment.id ? null : fragment.id))
                }
                className="h-6 w-6 p-0"
              >
                <Eye className="h-3.5 w-3.5" strokeWidth={1.75} />
              </Button>
            </div>
          </li>
        ))}
      </ul>

      {inspected && (
        <section
          data-testid="fragment-inspector-panel"
          className="flex flex-col gap-1 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-2)] p-2.5 font-mono text-[10px]"
        >
          <div className="font-sans text-[11px] font-semibold text-[var(--text-primary)]">
            {t("fragmentsInspectorTitle")}
          </div>
          <div className="text-[var(--text-secondary)]">alias: {inspected.alias}</div>
          <div className="truncate text-[var(--text-muted)]">id: {inspected.id}</div>
          <div className="truncate text-[var(--text-muted)]">
            sha512: {inspected.commitId.slice(0, 24)}...
          </div>
          <div className="text-[var(--text-secondary)]">
            layers: {inspected.layers.map((l) => l.layer_id).join(", ")}
          </div>
        </section>
      )}
    </div>
  );
}

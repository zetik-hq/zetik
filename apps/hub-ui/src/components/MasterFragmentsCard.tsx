import { useEffect, useState, type FormEvent } from "react";
import { Layers, Plus } from "lucide-react";
import { Badge, Button, SurfaceCard } from "@zetik/ui";
import type { HubApiClient } from "../api.js";
import { describeFourEyesError, type FourEyesFeedback } from "../four-eyes.js";
import type {
  FragmentCommitRecord,
  FragmentRecord,
  LifecycleState,
  TemplateCommitRecord,
} from "../types.js";

export interface MasterFragmentsCardProps {
  api: HubApiClient;
  tenantId: string;
  /** DRAFT template commits a fragment commit can be pinned into. */
  draftTemplateCommits: readonly TemplateCommitRecord[];
  /** Bumped by the parent after a signed transition so the list reloads. */
  refreshKey: number;
  onReview: (fragment: FragmentRecord, commit: FragmentCommitRecord, targetState: LifecycleState) => void;
  onFeedback: (feedback: FourEyesFeedback) => void;
  onDependencyAttached: () => void;
}

const DEFAULT_FRAGMENT_IR =
  '{"ir_version":"1.0","id":"0195f2c0-7a1b-7000-8000-0000000000f1","width_um":40000,"height_um":10000,"layers":[]}';

/**
 * Master Fragment authoring and governance: create fragments, record
 * immutable commits, submit them to QA, open Four-Eyes reviews, and pin a
 * fragment commit into a DRAFT template commit.
 */
export function MasterFragmentsCard({
  api,
  tenantId,
  draftTemplateCommits,
  refreshKey,
  onReview,
  onFeedback,
  onDependencyAttached,
}: MasterFragmentsCardProps) {
  const [fragments, setFragments] = useState<FragmentRecord[]>([]);
  const [selectedId, setSelectedId] = useState("");
  const [commits, setCommits] = useState<FragmentCommitRecord[]>([]);
  const [slug, setSlug] = useState("");
  const [name, setName] = useState("");
  const [irPayload, setIrPayload] = useState(DEFAULT_FRAGMENT_IR);
  const [pinTarget, setPinTarget] = useState("");
  const [pinAlias, setPinAlias] = useState("allergen_block");

  useEffect(() => {
    if (!tenantId) {
      setFragments([]);
      return;
    }
    void api
      .listFragments(tenantId)
      .then((list) => {
        setFragments(list);
        setSelectedId((current) => (list.some((f) => f.id === current) ? current : (list[0]?.id ?? "")));
      })
      .catch(() => setFragments([]));
  }, [api, tenantId, refreshKey]);

  useEffect(() => {
    if (!selectedId) {
      setCommits([]);
      return;
    }
    void api
      .listFragmentCommits(selectedId)
      .then(setCommits)
      .catch(() => setCommits([]));
  }, [api, selectedId, refreshKey]);

  useEffect(() => {
    if (!draftTemplateCommits.some((c) => c.id === pinTarget)) {
      setPinTarget(draftTemplateCommits[0]?.id ?? "");
    }
  }, [draftTemplateCommits, pinTarget]);

  const selected = fragments.find((f) => f.id === selectedId);

  async function handleCreateFragment(e: FormEvent) {
    e.preventDefault();
    try {
      const created = await api.createFragment(tenantId, slug.trim(), name.trim());
      setSlug("");
      setName("");
      setFragments(await api.listFragments(tenantId));
      setSelectedId(created.id);
      onFeedback({ kind: "ok", text: `Master Fragment "${created.name}" created.` });
    } catch (err) {
      onFeedback(describeFourEyesError(err, "ManageTemplates"));
    }
  }

  async function handleCreateCommit(e: FormEvent) {
    e.preventDefault();
    if (!selectedId) return;
    try {
      await api.createFragmentCommit(selectedId, irPayload, "Master Fragment revision");
      setCommits(await api.listFragmentCommits(selectedId));
      onFeedback({ kind: "ok", text: "Immutable SHA-512 fragment commit recorded." });
    } catch (err) {
      onFeedback(describeFourEyesError(err, "ManageTemplates"));
    }
  }

  async function handleSubmitQa(commitId: string) {
    try {
      await api.transitionFragmentCommit(commitId, "QA_REVIEW", "Submitted for QA review via hub-ui");
      setCommits(await api.listFragmentCommits(selectedId));
      onFeedback({ kind: "ok", text: `Fragment commit ${commitId} submitted to QA_REVIEW.` });
    } catch (err) {
      onFeedback(describeFourEyesError(err, "ManageTemplates"));
    }
  }

  async function handlePin(commitId: string) {
    if (!pinTarget) return;
    try {
      await api.attachTemplateFragmentDependency(pinTarget, commitId, pinAlias.trim());
      onDependencyAttached();
      onFeedback({
        kind: "ok",
        text: `Fragment commit ${commitId} pinned into template commit ${pinTarget} as "${pinAlias.trim()}".`,
      });
    } catch (err) {
      onFeedback(describeFourEyesError(err, "ManageTemplates"));
    }
  }

  return (
    <SurfaceCard elevation={1} className="space-y-3" data-testid="master-fragments-card">
      <h2 className="flex items-center gap-2 text-sm font-semibold text-[var(--text-primary)]">
        <Layers className="h-4 w-4 text-[var(--color-thermal-orange)]" />
        Master Fragments ({fragments.length})
      </h2>

      <form onSubmit={(e) => void handleCreateFragment(e)} className="flex gap-2">
        <input
          type="text"
          value={slug}
          onChange={(e) => setSlug(e.target.value)}
          placeholder="slug"
          aria-label="Fragment Slug"
          className="w-28 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-sm"
          required
        />
        <input
          type="text"
          value={name}
          onChange={(e) => setName(e.target.value)}
          placeholder="Fragment name"
          aria-label="Fragment Name"
          className="min-w-0 flex-1 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-sm"
          required
        />
        <Button type="submit" size="sm" variant="secondary">
          <Plus className="h-3.5 w-3.5" />
          Create Fragment
        </Button>
      </form>

      {fragments.length > 0 && (
        <div className="space-y-2">
          <select
            aria-label="Select Master Fragment"
            value={selectedId}
            onChange={(e) => setSelectedId(e.target.value)}
            className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-3 py-1.5 text-sm"
          >
            {fragments.map((f) => (
              <option key={f.id} value={f.id}>
                {f.name} ({f.slug}) — {f.lifecycle_state}
              </option>
            ))}
          </select>

          <form onSubmit={(e) => void handleCreateCommit(e)} className="flex gap-2">
            <input
              type="text"
              value={irPayload}
              onChange={(e) => setIrPayload(e.target.value)}
              aria-label="Fragment IR Payload"
              className="min-w-0 flex-1 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 font-mono text-xs"
              required
            />
            <Button type="submit" size="sm" variant="secondary">
              Record Fragment Commit
            </Button>
          </form>

          {draftTemplateCommits.length > 0 && (
            <div className="flex flex-wrap gap-2 text-xs">
              <select
                aria-label="Pin Target Template Commit"
                value={pinTarget}
                onChange={(e) => setPinTarget(e.target.value)}
                className="min-w-0 flex-1 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2 py-1"
              >
                {draftTemplateCommits.map((c) => (
                  <option key={c.id} value={c.id}>
                    Template draft {c.commit_message || c.id}
                  </option>
                ))}
              </select>
              <input
                type="text"
                value={pinAlias}
                onChange={(e) => setPinAlias(e.target.value)}
                aria-label="Fragment Alias"
                className="w-36 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2 py-1"
              />
            </div>
          )}

          {commits.map((c) => (
            <div
              key={c.id}
              data-testid="fragment-commit-row"
              className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-3 py-2 text-xs"
            >
              <div className="space-y-0.5">
                <Badge variant={c.lifecycle_state === "APPROVED_PROD" ? "optical" : "amber"}>
                  {c.lifecycle_state}
                </Badge>
                <div className="font-mono text-[11px] text-[var(--text-secondary)]">
                  {c.id} · SHA-512 {c.content_hash_hex.slice(0, 16)}...
                </div>
              </div>
              <div className="flex flex-wrap gap-1.5">
                {c.lifecycle_state === "DRAFT" && (
                  <Button type="button" size="sm" variant="secondary" onClick={() => void handleSubmitQa(c.id)}>
                    Submit Fragment QA_REVIEW
                  </Button>
                )}
                {c.lifecycle_state === "QA_REVIEW" && selected && (
                  <>
                    <Button type="button" size="sm" variant="primary" onClick={() => onReview(selected, c, "APPROVED_PROD")}>
                      Review Fragment (APPROVED_PROD)
                    </Button>
                    <Button type="button" size="sm" variant="outline" onClick={() => onReview(selected, c, "DRAFT")}>
                      Reject Fragment to DRAFT
                    </Button>
                  </>
                )}
                {c.lifecycle_state === "APPROVED_PROD" && selected && (
                  <Button type="button" size="sm" variant="danger" onClick={() => onReview(selected, c, "RETIRED")}>
                    Retire Fragment
                  </Button>
                )}
                {pinTarget && (
                  <Button type="button" size="sm" variant="outline" onClick={() => void handlePin(c.id)}>
                    Pin into Template Draft
                  </Button>
                )}
              </div>
            </div>
          ))}
        </div>
      )}
    </SurfaceCard>
  );
}

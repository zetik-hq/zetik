import {
  ImageOff,
  Layers,
  Minus,
  Plus,
  Printer,
  RefreshCw,
  RotateCcw,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  type AutoPrintTriggeredEvent,
  type ControlledReprintRequest,
  type ControlledReprintResponse,
  type MatchVerifyLockInfo,
  type PausedRfidJobSummary,
  type RfidDecision,
  type RfidFailoverAlert,
  type RfidReconciliationRequiredEvent,
  type RfidVoidState,
  type ScaleWeightSnapshot,
  type StationApiClient,
  type StationKioskSummary,
  type StationLicenseView,
  type StationPreviewResponse,
  type StationPrintJobSummary,
  type StationPrintResponse,
  type StationProductRecord,
  type StationProfileRecord,
  type StationStateSnapshot,
  type StationWorkOrderView,
  createHttpStationApiClient,
} from "./api.js";
import { type StationAudioFeedback, createStationAudioFeedback } from "./audio.js";
import { ControlledReprintModal } from "./components/ControlledReprintModal.js";
import { LicenseActivationPanel } from "./components/LicenseActivationPanel.js";
import { MatchVerifyLockOverlay } from "./components/MatchVerifyLockOverlay.js";
import { MatchVerifyStatusCard } from "./components/MatchVerifyStatusCard.js";
import { OperatorAuthGate } from "./components/OperatorAuthGate.js";
import { RfidDecisionPrompt } from "./components/RfidDecisionPrompt.js";
import { RfidFailoverBanner } from "./components/RfidFailoverBanner.js";
import { RfidVoidBanner } from "./components/RfidVoidBanner.js";
import { TopBar } from "./components/TopBar.js";
import { WeighingZone } from "./components/WeighingZone.js";
import { WorkOrderPickerModal } from "./components/WorkOrderPickerModal.js";
import { useGlobalHidScanner } from "./hidScanner.js";

export interface StationAppProps {
  apiClient?: StationApiClient;
  audioFeedback?: StationAudioFeedback;
}

/** Read-only/automatic station fields never rendered as editable operator inputs. */
const READ_ONLY_STATION_FIELDS = new Set([
  "weight",
  "tare",
  "gross",
  "net_weight",
  "sku",
  "gtin",
  "photo",
  "photo_url",
]);

export function StationApp({ apiClient, audioFeedback }: StationAppProps) {
  const client = useMemo(() => apiClient ?? createHttpStationApiClient(), [apiClient]);
  const audio = useMemo(() => audioFeedback ?? createStationAudioFeedback(), [audioFeedback]);

  const [kiosks, setKiosks] = useState<StationKioskSummary[]>([]);
  const [selectedStationId, setSelectedStationId] = useState<string>("");
  const [stationState, setStationState] = useState<StationStateSnapshot | null>(null);
  const [liveWeight, setLiveWeight] = useState<ScaleWeightSnapshot | null>(null);
  const [lastAutoPrint, setLastAutoPrint] = useState<AutoPrintTriggeredEvent | null>(null);
  const [audioMuted, setAudioMuted] = useState<boolean>(() => audio.isMuted());
  const [workOrders, setWorkOrders] = useState<StationWorkOrderView[]>([]);
  const [products, setProducts] = useState<StationProductRecord[]>([]);
  const [preview, setPreview] = useState<StationPreviewResponse | null>(null);
  const [quantity, setQuantity] = useState<number>(1);
  const [lastPrint, setLastPrint] = useState<StationPrintResponse | null>(null);
  const [rfidVoids, setRfidVoids] = useState<RfidVoidState | null>(null);
  const [rfidFailover, setRfidFailover] = useState<RfidFailoverAlert | null>(null);
  const [pausedRfidJobs, setPausedRfidJobs] = useState<PausedRfidJobSummary[]>([]);
  const [rfidResumeBusy, setRfidResumeBusy] = useState<boolean>(false);
  const [rfidResumeError, setRfidResumeError] = useState<string | null>(null);
  const [rfidDecision, setRfidDecision] = useState<RfidReconciliationRequiredEvent | null>(null);
  const [rfidDecisionBusy, setRfidDecisionBusy] = useState<boolean>(false);
  const [rfidDecisionError, setRfidDecisionError] = useState<string | null>(null);
  const [stationProfile, setStationProfile] = useState<StationProfileRecord | null>(null);
  const [reprintOpen, setReprintOpen] = useState<boolean>(false);
  const [recentJobs, setRecentJobs] = useState<StationPrintJobSummary[]>([]);
  const [loadingJobs, setLoadingJobs] = useState<boolean>(false);
  const [pickerOpen, setPickerOpen] = useState<boolean>(false);
  const [sseConnected, setSseConnected] = useState<boolean>(true);
  const [busy, setBusy] = useState<boolean>(false);
  const [unlockBusy, setUnlockBusy] = useState<boolean>(false);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);
  const [unlockError, setUnlockError] = useState<string | null>(null);
  const [lastScannedPayload, setLastScannedPayload] = useState<string | null>(null);
  const [liveLockInfo, setLiveLockInfo] = useState<MatchVerifyLockInfo | null>(null);
  const [operatorFieldValues, setOperatorFieldValues] = useState<Record<string, string>>({});
  const [activationOpen, setActivationOpen] = useState<boolean>(false);
  const [nodeLicense, setNodeLicense] = useState<StationLicenseView | null>(null);

  const prevStableRef = useRef<boolean>(false);
  const matchVerifyEpochRef = useRef<number>(0);
  const boundScaleIdRef = useRef<string | null>(null);
  boundScaleIdRef.current = stationState?.scale_id ?? null;
  const boundPoolIdRef = useRef<string | null>(null);
  boundPoolIdRef.current = stationState?.pool_id ?? null;

  // Initial kiosk discovery
  useEffect(() => {
    let active = true;
    void client
      .listKiosks()
      .then((list) => {
        if (!active) {
          return;
        }
        setKiosks(list);
        const queryStation =
          typeof window !== "undefined"
            ? new URLSearchParams(window.location.search).get("station")
            : null;
        const initial =
          list.find((k) => k.id === queryStation)?.id ?? list[0]?.id ?? "";
        setSelectedStationId(initial);
      })
      .catch((err: unknown) => {
        if (active) {
          setErrorMessage(err instanceof Error ? err.message : "Failed to load stations");
        }
      });
    return () => {
      active = false;
    };
  }, [client]);

  // Attempt session resume if cookie is already present
  useEffect(() => {
    if (!selectedStationId) {
      return;
    }
    let active = true;
    void client
      .getState(selectedStationId)
      .then((snapshot) => {
        if (active && snapshot.active_operator) {
          setStationState(snapshot);
        }
      })
      .catch(() => {
        // Not signed in yet; remain on OperatorAuthGate
      });
    return () => {
      active = false;
    };
  }, [client, selectedStationId]);

  const refreshPausedRfidJobs = useCallback(
    async (poolId: string | null) => {
      if (!client.listPausedRfidJobs || !poolId) {
        return;
      }
      try {
        const list = await client.listPausedRfidJobs(poolId);
        setPausedRfidJobs(list);
      } catch {
        // Keep last known paused RFID job state on transient errors
      }
    },
    [client],
  );

  // Load catalog & subscribe to SSE when signed in
  const activeOperatorId = stationState?.active_operator?.id ?? null;
  const activePoolId = stationState?.pool_id ?? null;

  useEffect(() => {
    if (!activeOperatorId || !activePoolId) {
      return;
    }
    void refreshPausedRfidJobs(activePoolId);
  }, [activeOperatorId, activePoolId, refreshPausedRfidJobs]);

  useEffect(() => {
    if (!activeOperatorId || !selectedStationId) {
      return;
    }
    let active = true;
    void Promise.all([
      client.listWorkOrders(),
      client.listProducts(),
      client.getProfile(selectedStationId).catch(() => null),
    ])
      .then(([woList, prodList, profile]) => {
        if (!active) {
          return;
        }
        setWorkOrders(woList);
        setProducts(prodList);
        setStationProfile(profile);
      })
      .catch((err: unknown) => {
        if (active) {
          setErrorMessage(err instanceof Error ? err.message : "Failed to load work orders");
        }
      });

    let prevSseConnected: boolean | null = null;
    const unsubscribe = client.subscribeEvents({
      onStationState: (incoming) => {
        if (incoming.station_id === selectedStationId) {
          setStationState(incoming);
          if (incoming.match_verify?.lock_info) {
            setLiveLockInfo(incoming.match_verify.lock_info);
          } else if (!incoming.match_verify_locked) {
            setLiveLockInfo(null);
          }
          if (incoming.last_weight) {
            setLiveWeight(incoming.last_weight);
          }
          if (
            incoming.weighing_phase === "OUT_OF_TOLERANCE" ||
            incoming.weighing_phase === "SCALE_FAULT"
          ) {
            audio.playAlertTone();
          }
        }
      },
      onMatchVerifyLocked: (event) => {
        if (event.station_id === selectedStationId) {
          matchVerifyEpochRef.current += 1;
          setUnlockError(null);
          setLiveLockInfo({
            phase: event.phase,
            expected: event.expected,
            scanned: event.scanned,
            reason: event.reason,
            operator_id: event.operator_id,
            work_order_id: event.work_order_id,
            locked_at: event.locked_at,
            ledger_ref: event.ledger_ref,
          });
          setStationState((prev) =>
            prev
              ? {
                  ...prev,
                  match_verify_locked: true,
                  ...(prev.match_verify
                    ? { match_verify: { ...prev.match_verify, locked: true } }
                    : {}),
                }
              : prev,
          );
          audio.playMismatchAlarm();
        }
      },
      onMatchVerifyCleared: (event) => {
        if (event.station_id === selectedStationId) {
          setLiveLockInfo(null);
          setUnlockError(null);
          setStationState((prev) =>
            prev
              ? {
                  ...prev,
                  match_verify_locked: false,
                  ...(prev.match_verify
                    ? { match_verify: { ...prev.match_verify, locked: false, lock_info: null } }
                    : {}),
                }
              : prev,
          );
          audio.playVerifySuccess();
        }
      },
      onRfidVoided: (event) => {
        if (boundPoolIdRef.current && event.pool_id === boundPoolIdRef.current) {
          setRfidVoids({
            job_id: event.job_id,
            void_count: event.void_count,
            sscc: event.sscc ?? null,
            reason: event.reason,
          });
          audio.playAlertTone();
        }
      },
      onRfidFailover: (event) => {
        if (boundPoolIdRef.current && event.pool_id === boundPoolIdRef.current) {
          setRfidFailover({ kind: "failover", event });
          audio.playAlertTone();
        }
      },
      onRfidPaused: (event) => {
        if (boundPoolIdRef.current && event.pool_id === boundPoolIdRef.current) {
          setRfidFailover({ kind: "paused", event });
          setRfidResumeError(null);
          void refreshPausedRfidJobs(boundPoolIdRef.current);
          audio.playAlertTone();
        }
      },
      onRfidResumed: (event) => {
        if (boundPoolIdRef.current && event.pool_id === boundPoolIdRef.current) {
          setRfidFailover((prev) =>
            prev?.kind === "paused" && prev.event.job_id === event.job_id ? null : prev,
          );
          setPausedRfidJobs((prev) => prev.filter((job) => job.job_id !== event.job_id));
          setRfidResumeError(null);
          void refreshPausedRfidJobs(boundPoolIdRef.current);
        }
      },
      onRfidReconciliationRequired: (event) => {
        if (boundPoolIdRef.current && event.pool_id === boundPoolIdRef.current) {
          setRfidDecision(event);
          setRfidDecisionError(null);
          audio.playAlertTone();
        }
      },
      onRfidReconciliationResolved: (event) => {
        setRfidDecision((prev) => (prev?.decision_id === event.decision_id ? null : prev));
      },
      onScaleWeight: (incoming) => {
        if (boundScaleIdRef.current && incoming.scale_id === boundScaleIdRef.current) {
          setLiveWeight(incoming);
          const nowStable = incoming.stable && incoming.status === "OK" && incoming.net_mg > 0;
          if (nowStable && !prevStableRef.current) {
            audio.playStableTick();
          }
          prevStableRef.current = nowStable;
        }
      },
      onAutoPrintTriggered: (evt) => {
        if (evt.station_id === selectedStationId) {
          setLastAutoPrint(evt);
          audio.playPrintChime();
        }
      },
      onConnectionChange: (connected) => {
        const reconnectedFromDrop = prevSseConnected === false && connected;
        prevSseConnected = connected;
        setSseConnected(connected);
        if (reconnectedFromDrop) {
          void client
            .getState(selectedStationId)
            .then((fresh) => {
              if (!active) {
                return;
              }
              setStationState(fresh);
              if (fresh.match_verify?.lock_info) {
                setLiveLockInfo(fresh.match_verify.lock_info);
              } else if (!fresh.match_verify_locked) {
                setLiveLockInfo(null);
              }
              if (fresh.last_weight) {
                setLiveWeight(fresh.last_weight);
              }
              void refreshPausedRfidJobs(fresh.pool_id);
            })
            .catch(() => {
              // Retain last known snapshot if re-sync fails transiently
            });
        }
      },
    });

    return () => {
      active = false;
      unsubscribe();
    };
  }, [activeOperatorId, audio, client, refreshPausedRfidJobs, selectedStationId]);

  // Operator-editable fields explicitly allowed by station profile `visible_fields`
  const editableFields = useMemo(() => {
    const configured = stationState?.visible_fields ?? stationProfile?.visible_fields ?? [];
    return configured.filter((field) => {
      const normalized = field.trim().toLowerCase();
      return normalized.length > 0 && !READ_ONLY_STATION_FIELDS.has(normalized);
    });
  }, [stationProfile?.visible_fields, stationState?.visible_fields]);

  const activeOperatorVariables = useMemo(() => {
    const vars: Record<string, string> = {};
    for (const field of editableFields) {
      const val = operatorFieldValues[field];
      if (val !== undefined && val !== "") {
        vars[field] = val;
      }
    }
    return Object.keys(vars).length > 0 ? vars : undefined;
  }, [editableFields, operatorFieldValues]);

  // Refresh live 1-bit monochrome thermal preview when station/work order changes
  const activeWorkOrderId = stationState?.active_work_order?.id ?? null;

  const refreshPreview = useCallback(async () => {
    if (!selectedStationId || !activeOperatorId) {
      return;
    }
    try {
      const rendered = await client.renderPreview(selectedStationId, activeOperatorVariables);
      setPreview(rendered);
    } catch (err: unknown) {
      setErrorMessage(err instanceof Error ? err.message : "Failed to render thermal preview");
    }
  }, [activeOperatorId, activeOperatorVariables, client, selectedStationId]);

  useEffect(() => {
    if (activeOperatorId && selectedStationId) {
      void refreshPreview();
    }
  }, [activeOperatorId, activeWorkOrderId, refreshPreview, selectedStationId]);

  const handleLogin = async (creds: { badge?: string; pin?: string }) => {
    if (!selectedStationId) {
      setErrorMessage("No station profile configured on Zetik Edge.");
      return;
    }
    setBusy(true);
    setErrorMessage(null);
    try {
      const snapshot = await client.login(selectedStationId, creds);
      setStationState(snapshot);
      setLastPrint(null);
    } catch (err: unknown) {
      setErrorMessage(err instanceof Error ? err.message : "Authentication failed");
    } finally {
      setBusy(false);
    }
  };

  const handleLogout = async () => {
    if (!selectedStationId) {
      return;
    }
    setBusy(true);
    try {
      await client.logout(selectedStationId);
    } catch {
      // Clear local session regardless
    } finally {
      setStationState(null);
      setPreview(null);
      setLastPrint(null);
      matchVerifyEpochRef.current += 1;
      setBusy(false);
    }
  };

  const handleSelectWorkOrder = async (selector: {
    work_order_id?: string;
    of_number?: string;
    product_id?: string;
  }) => {
    if (!selectedStationId) {
      return;
    }
    setBusy(true);
    setErrorMessage(null);
    try {
      matchVerifyEpochRef.current += 1;
      const snapshot = await client.selectWorkOrder(selectedStationId, selector);
      setStationState(snapshot);
    } catch (err: unknown) {
      setErrorMessage(err instanceof Error ? err.message : "Failed to select work order");
    } finally {
      setBusy(false);
    }
  };

  const handleResumeRfidJob = async (jobId: string) => {
    if (rfidResumeBusy || !client.resumePausedRfidJob) {
      return;
    }
    setRfidResumeBusy(true);
    setRfidResumeError(null);
    try {
      const result = await client.resumePausedRfidJob(jobId);
      setLastPrint(result);
      setRfidFailover((prev) =>
        prev?.kind === "paused" && prev.event.job_id === jobId ? null : prev,
      );
      setPausedRfidJobs((prev) => prev.filter((job) => job.job_id !== jobId));
      audio.playPrintChime();
      await refreshPausedRfidJobs(boundPoolIdRef.current);
    } catch (err: unknown) {
      setRfidResumeError(err instanceof Error ? err.message : "Failed to resume paused RFID job");
    } finally {
      setRfidResumeBusy(false);
    }
  };

  // The print request stays open while the edge waits for this decision, so
  // the prompt keeps its own busy flag instead of the shared print one.
  const handleRfidDecision = async (decision: RfidDecision) => {
    const pending = rfidDecision;
    if (!pending || rfidDecisionBusy || !client.decideRfidReconciliation) {
      return;
    }
    setRfidDecisionBusy(true);
    setRfidDecisionError(null);
    try {
      await client.decideRfidReconciliation(pending.decision_id, decision);
      setRfidDecision((prev) => (prev?.decision_id === pending.decision_id ? null : prev));
    } catch (err) {
      setRfidDecisionError(err instanceof Error ? err.message : "Failed to record the decision");
    } finally {
      setRfidDecisionBusy(false);
    }
  };

  const handlePrint = async () => {
    if (!selectedStationId || busy) {
      return;
    }
    setBusy(true);
    setErrorMessage(null);
    setRfidVoids(null);
    setRfidFailover(null);
    try {
      const printPayload = activeOperatorVariables
        ? { quantity, variables: activeOperatorVariables }
        : { quantity };
      const result = await client.printManual(selectedStationId, printPayload);
      setLastPrint(result);
      const voidCount = result.void_count ?? 0;
      setRfidVoids((prev) =>
        voidCount > 0
          ? {
              job_id: result.job_id,
              void_count: voidCount,
              sscc: prev?.job_id === result.job_id ? prev.sscc : null,
              reason: prev?.job_id === result.job_id ? prev.reason : null,
            }
          : null,
      );
      setLastAutoPrint(null);
      audio.playPrintChime();
      setStationState((prev) =>
        prev
          ? {
              ...prev,
              last_job_id: result.job_id,
              active_work_order: prev.active_work_order
                ? {
                    ...prev.active_work_order,
                    printed_quantity: prev.active_work_order.printed_quantity + result.total_labels,
                  }
                : null,
            }
          : prev,
      );
    } catch (err: unknown) {
      setErrorMessage(err instanceof Error ? err.message : "Print dispatch failed");
    } finally {
      setBusy(false);
    }
  };

  const handleToggleMute = () => {
    const next = !audioMuted;
    audio.setMuted(next);
    setAudioMuted(next);
  };

  const handleToggleAutoPrint = async (enabled: boolean) => {
    if (!selectedStationId || !client.setAutoPrint) {
      return;
    }
    setBusy(true);
    setErrorMessage(null);
    try {
      const updated = await client.setAutoPrint(selectedStationId, enabled);
      setStationState(updated);
    } catch (err: unknown) {
      setErrorMessage(err instanceof Error ? err.message : "Failed to update Auto-Print");
    } finally {
      setBusy(false);
    }
  };

  const handleScaleTare = async () => {
    if (!selectedStationId || !client.scaleTare) {
      return;
    }
    setBusy(true);
    setErrorMessage(null);
    try {
      const snap = await client.scaleTare(selectedStationId);
      setLiveWeight(snap);
    } catch (err: unknown) {
      setErrorMessage(err instanceof Error ? err.message : "Scale Tare command failed");
    } finally {
      setBusy(false);
    }
  };

  const handleScaleZero = async () => {
    if (!selectedStationId || !client.scaleZero) {
      return;
    }
    setBusy(true);
    setErrorMessage(null);
    try {
      const snap = await client.scaleZero(selectedStationId);
      setLiveWeight(snap);
    } catch (err: unknown) {
      setErrorMessage(err instanceof Error ? err.message : "Scale Zero command failed");
    } finally {
      setBusy(false);
    }
  };

  const handleOpenReprintModal = async () => {
    if (!selectedStationId) {
      return;
    }
    setReprintOpen(true);
    setLoadingJobs(true);
    try {
      const jobs = await client.listRecentJobs(selectedStationId, 20);
      setRecentJobs(jobs);
    } catch (err: unknown) {
      setErrorMessage(err instanceof Error ? err.message : "Failed to load recent print jobs");
    } finally {
      setLoadingJobs(false);
    }
  };

  const handleControlledReprint = async (
    payload: ControlledReprintRequest,
  ): Promise<ControlledReprintResponse> => {
    const resp = await client.reprintJob(selectedStationId, payload);
    setLastPrint({
      job_id: resp.job_id,
      status: resp.status,
      deduplicated: resp.deduplicated,
      total_labels: resp.total_labels,
      ledger_ref: resp.ledger_ref,
    });
    setRecentJobs((prev) =>
      prev.map((job) =>
        job.job_id === resp.original_job_id
          ? { ...job, reprint_count: resp.reprint_count }
          : job,
      ),
    );
    return resp;
  };

  const handleMatchVerifyScan = useCallback(
    async (payload: string) => {
      if (!selectedStationId || !client.verifyMatchScan || busy) {
        return;
      }
      matchVerifyEpochRef.current += 1;
      setBusy(true);
      setErrorMessage(null);
      try {
        const result = await client.verifyMatchScan(selectedStationId, { payload });
        setLastScannedPayload(result.scanned);
        setStationState(result.station_state);
        if (result.matched) {
          audio.playVerifySuccess();
        } else {
          setLiveLockInfo(
            result.station_state.match_verify?.lock_info ?? {
              phase: result.phase,
              expected: result.expected,
              scanned: result.scanned,
              reason: result.message,
              operator_id: stationState?.active_operator?.id ?? null,
              work_order_id: stationState?.active_work_order?.id ?? null,
              locked_at: result.station_state.updated_at,
              ledger_ref: result.ledger_ref,
            },
          );
          audio.playMismatchAlarm();
        }
      } catch (err: unknown) {
        setErrorMessage(err instanceof Error ? err.message : "Match & Verify scan failed");
      } finally {
        setBusy(false);
      }
    },
    [audio, busy, client, selectedStationId, stationState?.active_operator?.id, stationState?.active_work_order?.id],
  );

  const handleSupervisorUnlock = useCallback(
    async (credentials: { badge?: string; pin?: string; note?: string }) => {
      if (!selectedStationId || !client.unlockMatchVerify || unlockBusy) {
        return;
      }
      const startEpoch = matchVerifyEpochRef.current;
      setUnlockBusy(true);
      setUnlockError(null);
      try {
        const result = await client.unlockMatchVerify(selectedStationId, credentials);
        // If SSE cleared the lock and a subsequent scan or work-order switch already
        // advanced matchVerifyEpochRef, ignore this stale pre-scan snapshot.
        if (matchVerifyEpochRef.current === startEpoch) {
          setLiveLockInfo(null);
          setStationState(result.station_state);
          audio.playVerifySuccess();
        }
      } catch (err: unknown) {
        if (matchVerifyEpochRef.current === startEpoch) {
          setUnlockError(
            err instanceof Error ? err.message : "Supervisor unlock rejected",
          );
        }
      } finally {
        setUnlockBusy(false);
      }
    },
    [audio, client, selectedStationId, unlockBusy],
  );

  const matchVerifyStatus = stationState?.match_verify;
  const isLocked = Boolean(stationState?.match_verify_locked || matchVerifyStatus?.locked);
  const matchVerifyEnabled = Boolean(
    matchVerifyStatus?.pre_print_enabled || matchVerifyStatus?.post_print_enabled,
  );
  const printBlockedByMatchVerify =
    isLocked ||
    Boolean(matchVerifyStatus?.pre_print_enabled && !matchVerifyStatus.pre_print_verified) ||
    Boolean(matchVerifyStatus?.post_print_enabled && matchVerifyStatus.post_print_pending);

  // Global focus-free USB HID keyboard-wedge capture for Match & Verify scans & Supervisor badge unlock
  useGlobalHidScanner({
    enabled:
      Boolean(activeOperatorId) &&
      !pickerOpen &&
      !reprintOpen &&
      !activationOpen &&
      (matchVerifyEnabled || isLocked),
    onScan: (payload) => {
      if (isLocked) {
        void handleSupervisorUnlock({ badge: payload });
      } else {
        void handleMatchVerifyScan(payload);
      }
    },
  });

  const currentStationName =
    stationState?.station_name ??
    kiosks.find((k) => k.id === selectedStationId)?.name ??
    "Zetik Station";

  const activeWorkOrder = stationState?.active_work_order ?? null;

  const submitLicenseFrame = client.submitLicenseFrame;
  const openActivation = () => {
    setActivationOpen(true);
    void client
      .getLicense?.()
      .then(setNodeLicense)
      .catch(() => {
        // The panel still accepts frames; the fingerprint shows as unknown.
      });
  };

  return (
    <div className="station-obsidian flex min-h-screen flex-col">
      <TopBar
        stationName={currentStationName}
        operator={stationState?.active_operator ?? null}
        sseConnected={sseConnected}
        audioMuted={audioMuted}
        onToggleMute={handleToggleMute}
        onLogout={() => {
          void handleLogout();
        }}
      />

      {activationOpen && submitLicenseFrame ? (
        <main className="flex flex-1 flex-col p-5">
          <LicenseActivationPanel
            license={nodeLicense}
            submitFrame={submitLicenseFrame}
            onActivated={setNodeLicense}
            onClose={() => setActivationOpen(false)}
          />
        </main>
      ) : !stationState?.active_operator ? (
        <>
          <OperatorAuthGate
            kiosks={kiosks}
            selectedStationId={selectedStationId}
            onSelectStation={setSelectedStationId}
            onSubmitBadge={(badge) => handleLogin({ badge })}
            onSubmitPin={(pin) => handleLogin({ pin })}
            errorMessage={errorMessage}
            busy={busy}
          />
          {submitLicenseFrame && (
            <div className="flex justify-center pb-6">
              <button
                type="button"
                onClick={openActivation}
                className="station-btn-touch border border-[var(--border-subtle)] bg-[var(--surface-0)] px-5 text-sm font-bold text-[var(--text-secondary)] hover:border-[var(--color-thermal-orange)]"
              >
                Activate node license
              </button>
            </div>
          )}
        </>
      ) : (
        <main className="grid flex-1 grid-cols-1 gap-5 p-5 lg:grid-cols-12">
          <RfidFailoverBanner
            alert={rfidFailover}
            pausedJob={pausedRfidJobs[0] ?? null}
            resumeBusy={rfidResumeBusy}
            resumeError={rfidResumeError}
            onResume={(jobId) => {
              void handleResumeRfidJob(jobId);
            }}
          />
          <RfidVoidBanner voids={rfidVoids} />
          <RfidDecisionPrompt
            pending={rfidDecision}
            errorMessage={rfidDecisionError}
            busy={rfidDecisionBusy}
            onDecide={(decision) => void handleRfidDecision(decision)}
          />
          {errorMessage && (
            <div
              role="status"
              className="col-span-full rounded-[8px] border border-[#EF4444] bg-[#EF4444]/15 px-5 py-3 text-sm font-bold text-[#FEE2E2]"
            >
              {errorMessage}
            </div>
          )}

          {/* Left Zone: Product Reference Photo, Active OF, Locked Lot, Switcher */}
          <section className="station-card flex flex-col justify-between gap-4 p-5 lg:col-span-4">
            <div className="space-y-4">
              <div className="flex items-center justify-between">
                <span className="text-xs font-bold tracking-wider text-[var(--text-muted)] uppercase">
                  Active Work Order
                </span>
                <span className="font-mono text-xs text-[var(--text-secondary)]">
                  {activeWorkOrder ? activeWorkOrder.of_number : "NONE"}
                </span>
              </div>

              {activeWorkOrder ? (
                <>
                  <div className="station-well overflow-hidden p-2">
                    {activeWorkOrder.product.photo_url ? (
                      <img
                        src={activeWorkOrder.product.photo_url}
                        alt={activeWorkOrder.product.name}
                        className="h-44 w-full rounded-[6px] object-cover"
                      />
                    ) : (
                      <div className="flex h-44 w-full flex-col items-center justify-center gap-2 text-[var(--text-muted)]">
                        <ImageOff className="h-8 w-8" aria-hidden="true" />
                        <span className="text-xs">No local reference photo</span>
                      </div>
                    )}
                  </div>

                  <div>
                    <h2 className="text-xl font-bold text-[var(--text-primary)]">
                      {activeWorkOrder.product.name}
                    </h2>
                    <div className="mt-1 font-mono text-sm text-[var(--text-muted)]">
                      SKU {activeWorkOrder.product.sku}
                      {activeWorkOrder.product.gtin ? ` · GTIN ${activeWorkOrder.product.gtin}` : ""}
                    </div>
                  </div>

                  <div className="grid grid-cols-2 gap-3">
                    <div className="station-well p-3">
                      <div className="text-[11px] font-semibold tracking-wider text-[var(--text-muted)] uppercase">
                        Locked Lot
                      </div>
                      <div className="mt-1 font-mono text-lg font-bold text-[var(--text-primary)]">
                        {activeWorkOrder.locked_lot}
                      </div>
                    </div>
                    <div className="station-well p-3">
                      <div className="text-[11px] font-semibold tracking-wider text-[var(--text-muted)] uppercase">
                        Printed / Target
                      </div>
                      <div className="mt-1 font-mono text-lg font-bold text-[var(--text-primary)]">
                        {activeWorkOrder.printed_quantity} / {activeWorkOrder.target_quantity}
                      </div>
                    </div>
                  </div>
                </>
              ) : (
                <div className="station-well flex h-56 flex-col items-center justify-center gap-2 p-6 text-center text-[var(--text-muted)]">
                  <Layers className="h-8 w-8 text-[var(--text-muted)]" aria-hidden="true" />
                  <p className="text-sm font-semibold">No Work Order selected</p>
                  <p className="text-xs">Scan an OF barcode or pick a product below.</p>
                </div>
              )}

              {editableFields.length > 0 && (
                <div data-testid="station-visible-fields" className="space-y-3 pt-1">
                  <div className="text-[11px] font-semibold tracking-wider text-[var(--text-muted)] uppercase">
                    Operator Fields
                  </div>
                  {editableFields.map((field) => (
                    <label key={field} className="block space-y-1">
                      <span className="font-mono text-xs font-semibold text-[var(--text-secondary)]">
                        {field}
                      </span>
                      <input
                        type="text"
                        aria-label={field}
                        value={operatorFieldValues[field] ?? ""}
                        onChange={(e) =>
                          setOperatorFieldValues((prev) => ({
                            ...prev,
                            [field]: e.target.value,
                          }))
                        }
                        className="min-h-[64px] w-full rounded-[8px] border border-[var(--border-strong)] bg-[var(--surface-0)] px-4 font-mono text-base text-[var(--text-primary)] focus:border-[var(--color-thermal-orange)] focus:outline-none"
                      />
                    </label>
                  ))}
                </div>
              )}
            </div>

            <button
              type="button"
              onClick={() => setPickerOpen(true)}
              className="station-btn-touch w-full border border-[var(--border-strong)] bg-[var(--surface-0)] px-5 text-base font-bold text-[var(--text-primary)] hover:border-[var(--color-thermal-orange)]"
            >
              Change OF / Product
            </button>
          </section>

          {/* Center Zone: Live Weighing Zone, Auto-Print Status, Tare/Zero & Ledger Confirmation */}
          <WeighingZone
            stationState={stationState}
            liveWeight={liveWeight}
            lastPrint={lastPrint}
            lastAutoPrint={lastAutoPrint}
            busy={busy}
            onToggleAutoPrint={(enabled) => {
              void handleToggleAutoPrint(enabled);
            }}
            onTare={() => {
              void handleScaleTare();
            }}
            onZero={() => {
              void handleScaleZero();
            }}
          />

          {/* Right Zone: Live Monochrome Thermal Preview & Giant Thermal Orange IMPRIMER */}
          <section className="station-card flex flex-col justify-between gap-4 p-5 lg:col-span-4">
            <div className="space-y-3">
              <div className="flex items-center justify-between">
                <span className="text-xs font-bold tracking-wider text-[var(--text-muted)] uppercase">
                  Thermal Preview (1-Bit)
                </span>
                <button
                  type="button"
                  onClick={() => {
                    void refreshPreview();
                  }}
                  aria-label="Refresh preview"
                  className="station-btn-touch flex items-center gap-2 border border-[var(--border-subtle)] bg-[var(--surface-0)] px-4 text-xs font-semibold text-[var(--text-secondary)] hover:border-[var(--color-thermal-orange)]"
                >
                  <RefreshCw className="h-4 w-4" aria-hidden="true" />
                  <span>Refresh</span>
                </button>
              </div>

              <div className="antigravity-canvas-paper flex min-h-[210px] items-center justify-center rounded-[8px] border border-[var(--border-strong)] p-3">
                {preview?.png_base64 ? (
                  <img
                    src={`data:image/png;base64,${preview.png_base64}`}
                    alt="Thermal label preview"
                    className="max-h-48 max-w-full object-contain"
                  />
                ) : (
                  <span className="font-mono text-xs text-[#334155]">
                    Rendering monochrome preview...
                  </span>
                )}
              </div>
            </div>

            <div className="space-y-3">
              <MatchVerifyStatusCard
                status={matchVerifyStatus}
                lastScannedPayload={lastScannedPayload}
              />

              <div className="flex items-center justify-between gap-3">
                <span className="text-xs font-bold tracking-wider text-[var(--text-muted)] uppercase">
                  Quantity
                </span>
                <div className="flex items-center gap-2">
                  <button
                    type="button"
                    aria-label="Decrease quantity"
                    onClick={() => setQuantity((q) => Math.max(1, q - 1))}
                    className="station-btn-touch flex items-center justify-center border border-[var(--border-strong)] bg-[var(--surface-0)] text-[var(--text-primary)]"
                  >
                    <Minus className="h-6 w-6" aria-hidden="true" />
                  </button>
                  <span className="station-well flex min-h-[64px] min-w-[76px] items-center justify-center font-mono text-2xl font-bold text-[var(--text-primary)]">
                    {quantity}
                  </span>
                  <button
                    type="button"
                    aria-label="Increase quantity"
                    onClick={() => setQuantity((q) => Math.min(99, q + 1))}
                    className="station-btn-touch flex items-center justify-center border border-[var(--border-strong)] bg-[var(--surface-0)] text-[var(--text-primary)]"
                  >
                    <Plus className="h-6 w-6" aria-hidden="true" />
                  </button>
                </div>
              </div>

              <button
                type="button"
                disabled={busy || printBlockedByMatchVerify}
                onClick={() => {
                  void handlePrint();
                }}
                className="station-btn-primary flex min-h-[88px] w-full items-center justify-center gap-3 text-2xl uppercase"
              >
                <Printer className="h-7 w-7" aria-hidden="true" />
                <span>IMPRIMER</span>
              </button>

              <button
                type="button"
                disabled={busy}
                onClick={() => {
                  void handleOpenReprintModal();
                }}
                className="station-btn-touch flex min-h-[64px] w-full items-center justify-center gap-2.5 border border-[var(--border-strong)] bg-[var(--surface-0)] px-5 text-base font-bold text-[var(--text-primary)] hover:border-[var(--color-thermal-orange)]"
              >
                <RotateCcw className="h-5 w-5 text-[var(--color-thermal-orange)]" aria-hidden="true" />
                <span>Controlled Reprint</span>
              </button>
            </div>
          </section>
        </main>
      )}

      {reprintOpen && stationState?.active_operator && (
        <ControlledReprintModal
          operator={stationState.active_operator}
          jobs={recentJobs}
          loadingJobs={loadingJobs}
          reasons={stationProfile?.reprint_reasons ?? []}
          maxReprintsPerJob={stationProfile?.max_reprints_per_job ?? null}
          onSubmitReprint={handleControlledReprint}
          onClose={() => setReprintOpen(false)}
        />
      )}

      {pickerOpen && (
        <WorkOrderPickerModal
          workOrders={workOrders}
          products={products}
          activeWorkOrderId={activeWorkOrder?.id ?? null}
          onSelectByOf={(ofNum) => handleSelectWorkOrder({ of_number: ofNum })}
          onSelectByProduct={(prodId) => handleSelectWorkOrder({ product_id: prodId })}
          onSelectByWorkOrder={(woId) => handleSelectWorkOrder({ work_order_id: woId })}
          onClose={() => setPickerOpen(false)}
          busy={busy}
        />
      )}

      {isLocked && stationState?.active_operator && (
        <MatchVerifyLockOverlay
          lockInfo={liveLockInfo ?? matchVerifyStatus?.lock_info ?? null}
          errorMessage={unlockError}
          busy={unlockBusy}
          onUnlock={handleSupervisorUnlock}
        />
      )}
    </div>
  );
}

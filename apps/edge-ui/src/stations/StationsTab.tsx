import { useState } from "react";
import {
  ClipboardList,
  MonitorSmartphone,
  Package,
  Scale,
  ScanBarcode,
  Users,
} from "lucide-react";
import { Badge } from "@zetik/ui";
import type {
  CreateScaleInput,
  CreateStationOperatorInput,
  EdgeScaleRecord,
  PoolOverview,
  ScaleWeightSnapshot,
  ScaleWithHealth,
  StationOperatorRecord,
  StationProductRecord,
  StationProfileRecord,
  StationWorkOrderView,
  TemplateRecord,
  UpdateScaleInput,
  UpdateStationOperatorInput,
  UpsertStationProductInput,
  UpsertStationProfileInput,
  UpsertStationWorkOrderInput,
} from "../types.js";
import { HidScannerTestWidget } from "./HidScannerTestWidget.js";
import { OperatorsSection } from "./OperatorsSection.js";
import { ProductsCatalogSection } from "./ProductsCatalogSection.js";
import { ScalesCommissioningSection } from "./ScalesCommissioningSection.js";
import { StationProfilesSection } from "./StationProfilesSection.js";
import { WorkOrdersSection } from "./WorkOrdersSection.js";

export type StationsSubSection =
  | "profiles"
  | "products"
  | "work-orders"
  | "operators"
  | "scales"
  | "scanner";

export interface StationsTabProps {
  profiles: StationProfileRecord[];
  products: StationProductRecord[];
  workOrders: StationWorkOrderView[];
  operators: StationOperatorRecord[];
  scales: ScaleWithHealth[];
  liveScaleReadings: Record<string, ScaleWeightSnapshot>;
  templates: TemplateRecord[];
  pools: PoolOverview[];
  onCreateProfile: (input: UpsertStationProfileInput) => Promise<StationProfileRecord>;
  onUpdateProfile: (
    id: string,
    input: UpsertStationProfileInput,
  ) => Promise<StationProfileRecord>;
  onDeleteProfile: (id: string) => Promise<void>;
  onCreateProduct: (input: UpsertStationProductInput) => Promise<StationProductRecord>;
  onUpdateProduct: (
    id: string,
    input: UpsertStationProductInput,
  ) => Promise<StationProductRecord>;
  onDeleteProduct: (id: string) => Promise<void>;
  onCreateWorkOrder: (
    input: UpsertStationWorkOrderInput,
  ) => Promise<StationWorkOrderView>;
  onUpdateWorkOrder: (
    id: string,
    input: UpsertStationWorkOrderInput,
  ) => Promise<StationWorkOrderView>;
  onDeleteWorkOrder: (id: string) => Promise<void>;
  onCreateOperator: (
    input: CreateStationOperatorInput,
  ) => Promise<StationOperatorRecord>;
  onUpdateOperator: (
    id: string,
    input: UpdateStationOperatorInput,
  ) => Promise<StationOperatorRecord>;
  onDeleteOperator: (id: string) => Promise<void>;
  onCreateScale: (input: CreateScaleInput) => Promise<EdgeScaleRecord>;
  onUpdateScale: (id: string, input: UpdateScaleInput) => Promise<EdgeScaleRecord>;
  onDeleteScale: (id: string) => Promise<void>;
  onTareScale: (id: string) => Promise<ScaleWeightSnapshot>;
  onZeroScale: (id: string) => Promise<ScaleWeightSnapshot>;
}

export function StationsTab(props: StationsTabProps) {
  const [section, setSection] = useState<StationsSubSection>("profiles");

  const navItems: Array<{
    id: StationsSubSection;
    label: string;
    count?: number;
    icon: typeof MonitorSmartphone;
  }> = [
    {
      id: "profiles",
      label: "Station Profiles",
      count: props.profiles.length,
      icon: MonitorSmartphone,
    },
    {
      id: "products",
      label: "Product Catalog",
      count: props.products.length,
      icon: Package,
    },
    {
      id: "work-orders",
      label: "Work Orders (OF)",
      count: props.workOrders.length,
      icon: ClipboardList,
    },
    {
      id: "operators",
      label: "Operators",
      count: props.operators.length,
      icon: Users,
    },
    {
      id: "scales",
      label: "Scales & Telemetry",
      count: props.scales.length,
      icon: Scale,
    },
    {
      id: "scanner",
      label: "HID Scanner Test",
      icon: ScanBarcode,
    },
  ];

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-2 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-1)] p-2">
        {navItems.map((item) => {
          const Icon = item.icon;
          const active = section === item.id;
          return (
            <button
              key={item.id}
              type="button"
              data-testid={`stations-subtab-${item.id}`}
              onClick={() => setSection(item.id)}
              className={`inline-flex items-center gap-1.5 rounded-[var(--radius-control)] px-3 py-1.5 text-xs font-medium transition-colors ${
                active
                  ? "bg-[var(--color-thermal-orange)] text-[var(--color-thermal-orange-ink)]"
                  : "text-[var(--text-secondary)] hover:bg-[var(--surface-2)] hover:text-[var(--text-primary)]"
              }`}
            >
              <Icon className="h-3.5 w-3.5" />
              <span>{item.label}</span>
              {typeof item.count === "number" && (
                <Badge
                  variant={active ? "neutral" : "neutral"}
                  className="ml-0.5 px-1.5 py-0 text-[10px]"
                >
                  {item.count}
                </Badge>
              )}
            </button>
          );
        })}
      </div>

      {section === "profiles" && (
        <StationProfilesSection
          profiles={props.profiles}
          templates={props.templates}
          pools={props.pools}
          scales={props.scales}
          onCreate={props.onCreateProfile}
          onUpdate={props.onUpdateProfile}
          onDelete={props.onDeleteProfile}
        />
      )}

      {section === "products" && (
        <ProductsCatalogSection
          products={props.products}
          onCreate={props.onCreateProduct}
          onUpdate={props.onUpdateProduct}
          onDelete={props.onDeleteProduct}
        />
      )}

      {section === "work-orders" && (
        <WorkOrdersSection
          workOrders={props.workOrders}
          products={props.products}
          onCreate={props.onCreateWorkOrder}
          onUpdate={props.onUpdateWorkOrder}
          onDelete={props.onDeleteWorkOrder}
        />
      )}

      {section === "operators" && (
        <OperatorsSection
          operators={props.operators}
          onCreate={props.onCreateOperator}
          onUpdate={props.onUpdateOperator}
          onDelete={props.onDeleteOperator}
        />
      )}

      {section === "scales" && (
        <ScalesCommissioningSection
          scales={props.scales}
          liveReadings={props.liveScaleReadings}
          onCreate={props.onCreateScale}
          onUpdate={props.onUpdateScale}
          onDelete={props.onDeleteScale}
          onTare={props.onTareScale}
          onZero={props.onZeroScale}
        />
      )}

      {section === "scanner" && <HidScannerTestWidget />}
    </div>
  );
}

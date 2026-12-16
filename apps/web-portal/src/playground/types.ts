import type { ComponentType } from "react";
import type { PortalPageProps } from "../pages/types.js";
import type { PlaygroundScenarioId } from "../router.js";

/** Shared props contract injected into every Playground scenario component. */
export interface PlaygroundScenarioProps extends PortalPageProps {
  scenarioId: PlaygroundScenarioId;
}

/** Central registration map for the 4 Zetik Playground scenarios. */
export type PlaygroundScenarioRegistry = Readonly<
  Record<PlaygroundScenarioId, ComponentType<PlaygroundScenarioProps>>
>;

import type { PlaygroundScenarioId } from "../router.js";
import { Scenario1Inco } from "./Scenario1Inco.js";
import { Scenario2Migrate } from "./Scenario2Migrate.js";
import { Scenario3Station } from "./Scenario3Station.js";
import { Scenario4FourEyes } from "./Scenario4FourEyes.js";
import type { PlaygroundScenarioRegistry } from "./types.js";

export const PLAYGROUND_SCENARIO_IDS: readonly PlaygroundScenarioId[] = [1, 2, 3, 4];

/**
 * Central scenario registration map for `/playground` and `/fr/playground`.
 */
export const DEFAULT_PLAYGROUND_SCENARIOS: PlaygroundScenarioRegistry = {
  1: Scenario1Inco,
  2: Scenario2Migrate,
  3: Scenario3Station,
  4: Scenario4FourEyes,
};

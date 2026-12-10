import { Types } from "komodo_client";

const baseName = (path: string) => path.split("/").pop() ?? path;

/** The stack's units: the latest from the repo, else the deployed ones. */
const stackUnits = (info?: Types.StackInfo) =>
  info?.latest_units?.length ? info.latest_units : (info?.deployed_units ?? []);

/** The stack's `.build` units. */
export const stackBuilds = (info?: Types.StackInfo) =>
  stackUnits(info).filter((u) => u.kind === Types.QuadletKind.Build);

/**
 * The `.build` units a deploy with `no_cache` rebuilds: every one in the
 * stack, or with `service` (a unit file), the one its `Image=` names.
 * Matches the agent's choice in `bin/periphery/src/quadlet/deploy.rs`.
 */
export const buildsInScope = (
  info: Types.StackInfo | undefined,
  service?: string,
) => {
  const builds = stackBuilds(info);
  if (!service) return builds;
  const unit = stackUnits(info).find((u) => u.file === service);
  if (!unit) return [];
  if (unit.kind === Types.QuadletKind.Build) return [unit];
  if (!unit.image?.endsWith(".build")) return [];
  return builds.filter(
    (b) => b.file === unit.image || baseName(b.file) === unit.image,
  );
};

export const buildFileName = (unit: Types.QuadletUnit) => baseName(unit.file);

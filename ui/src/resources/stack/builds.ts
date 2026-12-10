import { Types } from "komodo_client";

const baseName = (path: string) => path.split("/").pop() ?? path;

/** The stack's units: the latest from the repo, else the deployed ones. */
const stackUnits = (info?: Types.StackInfo) =>
  info?.latest_units?.length ? info.latest_units : (info?.deployed_units ?? []);

/** The stack's `.build` units. */
const stackBuilds = (info?: Types.StackInfo) =>
  stackUnits(info).filter((u) => u.kind === Types.QuadletKind.Build);

/**
 * An image reference as podman stores a local build: `localhost/` when it
 * names no registry, `:latest` when it has no tag or digest. Same as
 * `normalize_image` in `lib/quadlet/src/unit.rs`.
 */
const normalizeImage = (image: string) => {
  image = image.trim();
  const slash = image.indexOf("/");
  const first = slash === -1 ? "" : image.slice(0, slash);
  const hasRegistry =
    first === "localhost" || first.includes(".") || first.includes(":");
  const name = hasRegistry ? image : `localhost/${image}`;
  const last = name.split("/").pop() ?? "";
  return last.includes(":") || last.includes("@") ? name : `${name}:latest`;
};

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
  const image = unit.image;
  if (!image) return [];
  if (image.endsWith(".build")) {
    return builds.filter(
      (b) => b.file === image || baseName(b.file) === image,
    );
  }
  // Image= naming one of a build's tags uses the build too.
  const wanted = normalizeImage(image);
  return builds.filter((b) =>
    (b.tags?.length ? b.tags : [b.name]).some(
      (tag) => !!tag && normalizeImage(tag) === wanted,
    ),
  );
};

export const buildFileName = (unit: Types.QuadletUnit) => baseName(unit.file);

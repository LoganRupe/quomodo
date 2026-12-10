import { useRead } from "@/lib/hooks";
import { Badge, Stack, Table, Text } from "@mantine/core";
import { Types } from "komodo_client";
import { useFullStack } from ".";

const UNITS: [number, string][] = [
  [365 * 24 * 3600, "year"],
  [30 * 24 * 3600, "month"],
  [24 * 3600, "day"],
  [3600, "hour"],
  [60, "minute"],
];

/** `23 days ago`, from unix ms. */
export const timeAgo = (ms: number, now = Date.now()) => {
  const secs = Math.max(0, Math.round((now - ms) / 1000));
  for (const [size, unit] of UNITS) {
    const n = Math.floor(secs / size);
    if (n >= 1) return `${n} ${unit}${n === 1 ? "" : "s"} ago`;
  }
  return "seconds ago";
};

/**
 * The stack's `.build` units with when their images were built, so it's
 * clear when a rebuild without cache is worth doing. Hidden without a
 * `.build`.
 */
export function StackBuildImages({ id }: { id: string }) {
  // The images on the Server are the deployed units' builds.
  const hasBuild = !!useFullStack(id)?.info?.deployed_units?.some(
    (u) => u.kind === Types.QuadletKind.Build,
  );
  const images = useRead(
    "ListStackBuildImages",
    { stack: id },
    { enabled: hasBuild, refetchInterval: 30_000 },
  ).data;
  if (!hasBuild || !images?.length) return null;
  return (
    <Stack gap="xs" className="bordered-light" bdrs="md" p="md">
      <Text fw="bold">Builds</Text>
      <Table>
        <Table.Thead>
          <Table.Tr>
            <Table.Th>Build</Table.Th>
            <Table.Th>Image</Table.Th>
            <Table.Th>Built</Table.Th>
            <Table.Th>State</Table.Th>
          </Table.Tr>
        </Table.Thead>
        <Table.Tbody>
          {images.map((image) => (
            <Table.Tr key={image.file}>
              <Table.Td ff="monospace">{image.file}</Table.Td>
              <Table.Td ff="monospace">{image.image}</Table.Td>
              <Table.Td
                title={
                  image.created != null
                    ? new Date(image.created).toLocaleString()
                    : undefined
                }
              >
                {image.created != null ? timeAgo(image.created) : "-"}
              </Table.Td>
              <Table.Td>
                {image.id ? (
                  <Badge color="green" variant="light">
                    Built
                  </Badge>
                ) : (
                  <Badge color="gray" variant="light">
                    Not built
                  </Badge>
                )}
              </Table.Td>
            </Table.Tr>
          ))}
        </Table.Tbody>
      </Table>
    </Stack>
  );
}

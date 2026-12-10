import { useExecute, useInvalidate, useRead } from "@/lib/hooks";
import { Types } from "komodo_client";
import { useFullStack, useStack } from ".";
import { ConfirmButton } from "mogh_ui";
import { ICONS } from "@/lib/icons";
import ConfirmModalWithDisable from "@/components/confirm-modal-with-disable";
import { EXECUTION_ACTION_STATE_REQUERY_MS } from "@/lib/utils";
import { ActionIcon, Checkbox, Group, Menu } from "@mantine/core";
import { ChevronDown } from "lucide-react";
import { useState } from "react";
import { buildFileName, buildsInScope } from "./builds";

const useInvalidateActionState = () => {
  const invalidate = useInvalidate();
  return {
    onSuccess: () =>
      setTimeout(
        () => invalidate(["GetStackActionState"]),
        EXECUTION_ACTION_STATE_REQUERY_MS,
      ),
  };
};

export const DeployStack = ({
  id,
  service,
}: {
  id: string;
  service?: string;
}) => {
  const stack = useStack(id);
  const state = stack?.info.state;
  const { mutateAsync: deploy, isPending } = useExecute(
    "DeployStack",
    useInvalidateActionState(),
  );
  const deploying = useRead(
    "GetStackActionState",
    { stack: id },
    { refetchInterval: 5_000 },
  ).data?.deploying;
  const services = useRead("ListStackServices", { stack: id }).data;
  const container_state =
    (service
      ? services?.find((s) => s.service === service)?.container?.state
      : undefined) ?? Types.ContainerStateStatusEnum.Empty;
  const info = useFullStack(id)?.info;
  const builds = buildsInScope(info, service);
  const noConfirm = useRead("GetCoreInfo", {}).data?.disable_confirm_dialog;
  // Unticked on every open: a slow rebuild is never the default.
  const [noCache, setNoCache] = useState(false);

  if (!stack || state === Types.StackState.Unknown) {
    return null;
  }
  // Deployed units count even when the stack is Down with no containers,
  // so a build can still be rebuilt without cache.
  const stackDeployed =
    !!info?.deployed_units?.length ||
    (state !== undefined &&
      [
        Types.StackState.Running,
        Types.StackState.Paused,
        Types.StackState.Stopped,
        Types.StackState.Restarting,
        Types.StackState.Unhealthy,
      ].includes(state));
  const deployed =
    stackDeployed ||
    (service !== undefined &&
      container_state !== Types.ContainerStateStatusEnum.Empty);

  const run = (no_cache: boolean) =>
    deploy({ stack: id, services: service ? [service] : [], no_cache });
  const buildNames = builds.map(buildFileName);

  if (builds.length && (noConfirm || !deployed)) {
    // No dialog to hold the checkbox (confirm dialogs are off, or a first
    // deploy, which never asks): the rebuild is a menu choice.
    return (
      <Group gap={0} wrap="nowrap">
        <ConfirmButton
          icon={<ICONS.Deploy size="1rem" />}
          onClick={() => run(false)}
          disabled={isPending}
          loading={isPending || deploying}
          style={{ borderTopRightRadius: 0, borderBottomRightRadius: 0 }}
        >
          Deploy
        </ConfirmButton>
        <Menu position="bottom-end">
          <Menu.Target>
            <ActionIcon
              size={36}
              disabled={isPending || deploying}
              aria-label="Deploy options"
              style={{ borderTopLeftRadius: 0, borderBottomLeftRadius: 0 }}
            >
              <ChevronDown size="1rem" />
            </ActionIcon>
          </Menu.Target>
          <Menu.Dropdown>
            <Menu.Item onClick={() => run(false)}>Deploy</Menu.Item>
            <Menu.Item onClick={() => run(true)}>
              Deploy and rebuild images
            </Menu.Item>
          </Menu.Dropdown>
        </Menu>
      </Group>
    );
  }

  if (deployed) {
    return (
      <ConfirmModalWithDisable
        confirmText={`${stack?.name}${service ? ` - ${service}` : ""}`}
        icon={<ICONS.Deploy size="1rem" />}
        onConfirm={() => run(noCache)}
        onExitTransitionEnd={() => setNoCache(false)}
        additional={
          builds.length ? (
            <Checkbox
              checked={noCache}
              onChange={(e) => setNoCache(e.currentTarget.checked)}
              label={
                service
                  ? `Rebuild ${buildNames.join(", ")} without cache`
                  : "Rebuild images without cache"
              }
              description={`Runs ${buildNames.join(", ")} from scratch, so steps like apk upgrade run again. Slower than a normal deploy. Containers restart only if the image changed.`}
            />
          ) : undefined
        }
        disabled={isPending}
        loading={isPending || deploying}
      >
        Deploy
      </ConfirmModalWithDisable>
    );
  }

  return (
    <ConfirmButton
      icon={<ICONS.Deploy size="1rem" />}
      onClick={() => deploy({ stack: id, services: service ? [service] : [] })}
      disabled={isPending}
      loading={isPending || deploying}
    >
      Deploy
    </ConfirmButton>
  );
};

export const DestroyStack = ({ id }: { id: string }) => {
  const stack = useStack(id);
  const state = stack?.info.state;
  const { mutateAsync: destroy, isPending } = useExecute(
    "DestroyStack",
    useInvalidateActionState(),
  );
  const destroying = useRead(
    "GetStackActionState",
    { stack: id },
    { refetchInterval: 5_000 },
  ).data?.destroying;

  if (
    !stack ||
    state === undefined ||
    [Types.StackState.Unknown, Types.StackState.Down].includes(state)
  ) {
    return null;
  }

  return (
    <ConfirmModalWithDisable
      confirmText={stack.name}
      icon={<ICONS.Destroy size="1rem" />}
      onConfirm={() => destroy({ stack: id })}
      disabled={isPending}
      loading={isPending || destroying}
    >
      Destroy
    </ConfirmModalWithDisable>
  );
};

export const PullStack = ({
  id,
  service,
}: {
  id: string;
  service?: string;
}) => {
  const stack = useStack(id);
  const { mutate: pull, isPending: pullPending } = useExecute(
    "PullStack",
    useInvalidateActionState(),
  );
  const actionState = useRead(
    "GetStackActionState",
    { stack: id },
    { refetchInterval: 5_000 },
  ).data;

  if (!stack || stack.info.missing_units) {
    return null;
  }

  return (
    <ConfirmButton
      icon={<ICONS.Pull size="1rem" />}
      onClick={() => pull({ stack: id, services: service ? [service] : [] })}
      disabled={pullPending}
      loading={pullPending || actionState?.pulling}
    >
      {`Pull Image${service ? "" : "s"}`}
    </ConfirmButton>
  );
};

export const RestartStack = ({
  id,
  service,
}: {
  id: string;
  service?: string;
}) => {
  const stack = useStack(id);
  const state = stack?.info.state;
  const { mutateAsync: restart, isPending: restartPending } = useExecute(
    "RestartStack",
    useInvalidateActionState(),
  );
  const actionState = useRead(
    "GetStackActionState",
    { stack: id },
    { refetchInterval: 5_000 },
  ).data;
  const services = useRead("ListStackServices", { stack: id }).data;
  const container_state =
    (service
      ? services?.find((s) => s.service === service)?.container?.state
      : undefined) ?? Types.ContainerStateStatusEnum.Empty;

  if (
    !stack ||
    (service && container_state !== Types.ContainerStateStatusEnum.Running) ||
    // Only show if running or unhealthy
    (state !== Types.StackState.Running && state !== Types.StackState.Unhealthy)
  ) {
    return null;
  }

  return (
    <ConfirmModalWithDisable
      confirmText={`${stack?.name}${service ? ` - ${service}` : ""}`}
      icon={<ICONS.Restart size="1rem" />}
      onConfirm={() =>
        restart({ stack: id, services: service ? [service] : [] })
      }
      disabled={restartPending}
      loading={restartPending || actionState?.restarting}
    >
      Restart
    </ConfirmModalWithDisable>
  );
};

export const StartStopStack = ({
  id,
  service,
}: {
  id: string;
  service?: string;
}) => {
  const stack = useStack(id);
  const state = stack?.info.state ?? Types.StackState.Unknown;
  const { mutate: start, isPending: startPending } = useExecute(
    "StartStack",
    useInvalidateActionState(),
  );
  const { mutateAsync: stop, isPending: stopPending } = useExecute(
    "StopStack",
    useInvalidateActionState(),
  );
  const actionState = useRead(
    "GetStackActionState",
    { stack: id },
    { refetchInterval: 5_000 },
  ).data;
  const services = useRead("ListStackServices", { stack: id }).data;
  const found = service
    ? services?.find((s) => s.service === service)
    : undefined;
  const container_state =
    found?.container?.state ?? Types.ContainerStateStatusEnum.Empty;

  if (
    !stack ||
    [Types.StackState.Down, Types.StackState.Unknown].includes(state) ||
    // A one-shot has Run instead.
    found?.unit.runs_and_exits
  ) {
    return null;
  }

  const showStart = service
    ? ((container_state &&
        container_state !== Types.ContainerStateStatusEnum.Running) ??
      false)
    : state !== Types.StackState.Running;
  const showStop = service
    ? ((container_state &&
        container_state !== Types.ContainerStateStatusEnum.Exited) ??
      false)
    : state !== Types.StackState.Stopped;

  return (
    <>
      {showStart && (
        <ConfirmButton
          icon={<ICONS.Start size="1rem" />}
          onClick={() =>
            start({ stack: id, services: service ? [service] : [] })
          }
          disabled={startPending}
          loading={startPending || actionState?.starting}
        >
          Start
        </ConfirmButton>
      )}
      {showStop && (
        <ConfirmModalWithDisable
          confirmText={`${stack?.name}${service ? ` - ${service}` : ""}`}
          icon={<ICONS.Stop size="1rem" />}
          onConfirm={() =>
            stop({ stack: id, services: service ? [service] : [] })
          }
          disabled={stopPending}
          loading={stopPending || actionState?.stopping}
        >
          Stop
        </ConfirmModalWithDisable>
      )}
    </>
  );
};

/** Run a one-shot unit now, as its timer would. Shown whatever the
 * stack's state: a stack whose units are all one-shots reads Down. */
export const RunOneShot = ({
  id,
  service,
}: {
  id: string;
  service?: string;
}) => {
  const stack = useStack(id);
  const { mutate: start, isPending } = useExecute(
    "StartStack",
    useInvalidateActionState(),
  );
  const starting = useRead(
    "GetStackActionState",
    { stack: id },
    { refetchInterval: 5_000 },
  ).data?.starting;
  const unit = useRead("ListStackServices", { stack: id }).data?.find(
    (s) => s.service === service,
  )?.unit;

  if (
    !stack ||
    !service ||
    !unit?.runs_and_exits ||
    stack.info.state === Types.StackState.Unknown
  ) {
    return null;
  }

  return (
    <ConfirmButton
      icon={<ICONS.Run size="1rem" />}
      onClick={() => start({ stack: id, services: [service] })}
      disabled={isPending}
      loading={isPending || starting}
    >
      Run
    </ConfirmButton>
  );
};

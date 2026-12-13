import { Component, ReactNode } from "react";
import { Alert, Button, Stack, Text } from "@mantine/core";

/**
 * Shows an error in place of the children when rendering them throws,
 * so the rest of the app stays usable. Clears when `resetKey` changes.
 */
export default class ErrorBoundary extends Component<
  { resetKey: string; children: ReactNode },
  { error?: unknown }
> {
  state: { error?: unknown } = {};

  static getDerivedStateFromError(error: unknown) {
    return { error: error ?? new Error("Unknown error") };
  }

  componentDidUpdate(prev: { resetKey: string }) {
    if (this.state.error && prev.resetKey !== this.props.resetKey) {
      this.setState({ error: undefined });
    }
  }

  render() {
    const { error } = this.state;
    if (!error) return this.props.children;
    return (
      <Alert color="red" title="This page hit an error" m="md">
        <Stack align="flex-start">
          <Text ff="monospace" fz="sm">
            {error instanceof Error ? error.message : String(error)}
          </Text>
          <Button
            variant="default"
            onClick={() => this.setState({ error: undefined })}
          >
            Try again
          </Button>
        </Stack>
      </Alert>
    );
  }
}

import { Component, type ErrorInfo, type ReactNode } from "react";

interface ErrorBoundaryProps {
  children: ReactNode;
  /** What to show instead of the failed subtree. */
  fallback: ReactNode | ((error: Error, reset: () => void) => ReactNode);
  onError?(error: Error, info: ErrorInfo): void;
}

interface ErrorBoundaryState {
  error: Error | null;
}

/**
 * Keeps a render failure inside the part of the tree that caused it. The window is frameless and
 * hides on demand, so an uncaught error that unmounts everything would leave a blank rectangle the
 * user cannot diagnose.
 */
export class ErrorBoundary extends Component<ErrorBoundaryProps, ErrorBoundaryState> {
  override state: ErrorBoundaryState = { error: null };

  static getDerivedStateFromError(error: Error): ErrorBoundaryState {
    return { error };
  }

  override componentDidCatch(error: Error, info: ErrorInfo): void {
    this.props.onError?.(error, info);
  }

  private reset = () => this.setState({ error: null });

  override render(): ReactNode {
    const { error } = this.state;
    if (!error) return this.props.children;
    const { fallback } = this.props;
    return typeof fallback === "function" ? fallback(error, this.reset) : fallback;
  }
}

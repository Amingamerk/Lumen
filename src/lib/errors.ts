/** Rust commands reject with a string; the Tauri API itself throws errors. */
export function describeError(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

export interface FailureState {
  error: string | null;
  failedAt: number;
}

let failureSequence = 0;

/** Records each failure, even when it repeats the same message. */
export function setFailure(
  state: FailureState,
  error: unknown,
): { error: string; failedAt: number } {
  const failure = { error: describeError(error), failedAt: ++failureSequence };
  state.error = failure.error;
  state.failedAt = failure.failedAt;
  return failure;
}

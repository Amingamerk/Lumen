import type { LoadingStage, PlaybackStatus } from './ipc';

const STAGE_WORDS: Record<LoadingStage['stage'], string> = {
  resolving: 'Resolving…',
  waiting: 'Almost ready…',
  opening: 'Buffering…',
};

/** What a loading song is doing, in words. A lost stream only says it reconnects. */
export function stageWords(
  status: PlaybackStatus,
  stage: LoadingStage | null | undefined,
): string | undefined {
  return status === 'loading' && stage ? STAGE_WORDS[stage.stage] : undefined;
}

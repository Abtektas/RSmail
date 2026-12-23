import type { Health } from './api';
import { strings } from './strings';

/** "12 min" or "10 h" since `unix`, by the wall clock. */
export function span(unix: number, nowSec: number): string | null {
  const s = Math.max(0, Math.round(nowSec - unix));
  if (s < 60) return null;
  if (s < 3600) return `${Math.floor(s / 60)} min`;
  return `${Math.floor(s / 3600)} h`;
}

/**
 * The sidebar's sync line. Times come from `lastSuccessAt` and the wall
 * clock at render time: the core's warning text is written once and its
 * minutes leave out the time the Mac slept.
 */
export function healthStatus(health: Health, nowSec: number): string {
  if (health.problem?.kind === 'signed_out') return strings.notSignedIn;
  if (health.problem?.kind === 'keychain') return strings.keychainStatus;
  if (health.lastSuccessAt === null) return health.problem ? strings.initialSyncFailed : strings.initialSync;
  const since = span(health.lastSuccessAt, nowSec);
  if (health.warning) return strings.notSynced(since ?? '1 min');
  if (!health.connected) return strings.offline;
  return strings.syncedAt(since ? `${since} ago` : 'just now');
}

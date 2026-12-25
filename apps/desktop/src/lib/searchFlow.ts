import type { Hit, Id } from './api';

export interface SearchApi {
  searchLocal(q: string, limit: number): Promise<Hit[]>;
  searchServer(q: string, limit: number, exclude: Id[]): Promise<Hit[]>;
}

export interface SearchState {
  query: string;
  local: Hit[];
  /** Hits from Gmail, shown under the "From Gmail" divider. */
  server: Hit[];
  localPending: boolean;
  serverPending: boolean;
  serverFailed: boolean;
}

export const LIMIT = 50;

/**
 * Operators only Gmail understands; mirrors `SERVER_OPS` in
 * `crates/core/src/search.rs`. Such a query has no local answer.
 */
const SERVER_OPS = new Set([
  'label', 'in', 'is', 'older_than', 'newer_than', 'after', 'before', 'older', 'newer', 'cc', 'bcc',
  'filename', 'larger', 'smaller', 'size', 'category', 'list', 'deliveredto', 'rfc822msgid', 'around', 'has',
]);

export function isServerOnly(q: string): boolean {
  const tokens = q.match(/"[^"]*"?|\S+/g) ?? [];
  return tokens.some((tok) => {
    if (tok.startsWith('"')) return false;
    const m = tok.match(/^([A-Za-z_]+):(.+)$/);
    if (!m) return false;
    const op = m[1].toLowerCase();
    const value = m[2].toLowerCase();
    if (op === 'has' && value === 'attachment') return false;
    if (op === 'is' && (value === 'unread' || value === 'starred')) return false;
    return SERVER_OPS.has(op);
  });
}

let generation = 0;

/**
 * Local hits first, at once; then, when there are fewer than LIMIT (or
 * only Gmail can answer), Gmail's extra hits. A newer `run` makes every
 * later result of this one disappear.
 */
export function run(q: string, api: SearchApi, onUpdate: (s: SearchState) => void): void {
  const gen = ++generation;
  const live = () => gen === generation;
  const state: SearchState = {
    query: q,
    local: [],
    server: [],
    localPending: true,
    serverPending: false,
    serverFailed: false,
  };
  const emit = () => live() && onUpdate({ ...state });

  const server = (limit: number) => {
    state.serverPending = true;
    emit();
    api
      .searchServer(q, limit, state.local.map((h) => h.thrid))
      .then(
        (hits) => (state.server = hits),
        () => (state.serverFailed = true),
      )
      .finally(() => {
        state.serverPending = false;
        emit();
      });
  };

  if (isServerOnly(q)) {
    state.localPending = false;
    server(LIMIT);
    return;
  }
  emit();
  api.searchLocal(q, LIMIT).then(
    (hits) => {
      if (!live()) return;
      state.local = hits;
      state.localPending = false;
      if (hits.length < LIMIT) server(LIMIT - hits.length);
      else emit();
    },
    () => {
      if (!live()) return;
      state.localPending = false;
      server(LIMIT);
    },
  );
}

import { vi } from 'vitest';
import { isServerOnly, run, type SearchApi, type SearchState } from './searchFlow';
import type { Hit } from './api';

const hit = (thrid: string): Hit => ({
  thrid,
  msgid: thrid,
  from: { name: null, address: 'a@x.no', raw: '' },
  date: 1,
  subject: [{ text: 's', hit: false }],
  snippet: [],
  hasAttachments: false,
});

function deferred<T>() {
  let resolve!: (v: T) => void;
  const promise = new Promise<T>((r) => (resolve = r));
  return { promise, resolve };
}

const settle = () => new Promise((r) => setTimeout(r, 0));

test('local_first_then_server', async () => {
  const server = deferred<Hit[]>();
  const api: SearchApi = {
    searchLocal: vi.fn().mockResolvedValue([hit('1')]),
    searchServer: vi.fn().mockReturnValue(server.promise),
  };
  const updates: SearchState[] = [];
  run('northwind', api, (s) => updates.push(structuredClone(s)));
  await settle();
  expect(updates.at(-1)).toMatchObject({ local: [hit('1')], server: [], serverPending: true });
  expect(api.searchServer).toHaveBeenCalledWith('northwind', 49, ['1']);
  server.resolve([hit('2')]);
  await settle();
  expect(updates.at(-1)).toMatchObject({ local: [hit('1')], server: [hit('2')], serverPending: false });
});

test('stale_server_results_dropped', async () => {
  const first = deferred<Hit[]>();
  const api: SearchApi = {
    searchLocal: vi.fn().mockResolvedValue([]),
    searchServer: vi.fn().mockReturnValueOnce(first.promise).mockResolvedValue([]),
  };
  const a: SearchState[] = [];
  const b: SearchState[] = [];
  run('first', api, (s) => a.push(structuredClone(s)));
  await settle();
  run('second', api, (s) => b.push(structuredClone(s)));
  first.resolve([hit('9')]);
  await settle();
  expect(a.some((s) => s.server.length > 0)).toBe(false);
  expect(b.flatMap((s) => s.server)).toEqual([]);
});

test('server_only_query_skips_local_wait', async () => {
  const local = deferred<Hit[]>();
  const api: SearchApi = {
    searchLocal: vi.fn().mockReturnValue(local.promise),
    searchServer: vi.fn().mockResolvedValue([hit('5')]),
  };
  const updates: SearchState[] = [];
  run('label:work older_than:1y', api, (s) => updates.push(structuredClone(s)));
  await settle();
  expect(api.searchLocal).not.toHaveBeenCalled();
  expect(api.searchServer).toHaveBeenCalledWith('label:work older_than:1y', 50, []);
  expect(updates.at(-1)).toMatchObject({ local: [], server: [hit('5')], serverPending: false });
});

test('is_unread_and_is_starred_are_answered_here', () => {
  for (const q of ['is:unread', 'IS:Starred invoice', 'has:attachment']) expect(isServerOnly(q)).toBe(false);
  for (const q of ['is:important', 'is:unread label:work']) expect(isServerOnly(q)).toBe(true);
});

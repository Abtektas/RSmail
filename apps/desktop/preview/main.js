// Stands in for the Rust side: what the window asks for, with made-up mail.
// In the address: density=compact, p=<unread promotions>, none (nothing unread), accounts=<how many> (0: signed out).
import { mount } from 'svelte';
import '/src/lib/theme.css';
import App from '/src/App.svelte';
import { api, shownAccount } from '/src/lib/api.ts';
import { defaults } from '/src/lib/settings/testSettings.ts';

const q = new URLSearchParams(location.search);
const now = Math.floor(Date.now() / 1000);
const appearance = { theme: 'system', density: q.get('density') ?? 'comfortable', textSize: 'normal', mailWidth: 'comfortable' };
const snippet = 'The board has asked three firms for a price and needs an answer.';
const names = ['me', 'club', 'work', 'old'];
let accounts = names.slice(0, Number(q.get('accounts') ?? 1)).map((name, i) => ({ number: i + 1, email: `${name}@x.example`, open: true }));
let nextNumber = accounts.length + 1;
function signIn(number, email) {
  let account = accounts.find((a) => (number ? a.number === number : a.email === email));
  if (!account) accounts = [...accounts, (account = { number: nextNumber++, email, open: true })];
  return account;
}
const mails = [
  ['Ann Berg', 'New roof for the boat house'],
  ['Harbour Office', 'Berth prices next year'],
  ['Ola Nordmann', 'Photos from Sunday'],
  ['Library', 'Your loan ends soon'],
  ['Kari Vik', 'Dinner on Friday?'],
  ['Rowing Club', 'Minutes of the meeting'],
];
const starred = new Set(['1-2', '1-5', '2-1']);
const unread = new Set(q.has('none') ? [] : ['1-2', '1-4', '2-3']);

const threads = () =>
  mails.map(([name, subject], i) => {
    const thrid = `${shownAccount()}-${i + 1}`;
    return {
      thrid,
      subject,
      snippet,
      participants: [{ name, address: `a${i}@x.example`, raw: '' }],
      lastDate: now - i * 7000,
      messageCount: i === 1 ? 3 : 1,
      unread: unread.has(thrid),
      hasAttachments: i === 1,
      starred: starred.has(thrid),
    };
  });

function thread(id) {
  const t = threads()[Number(id.split('-')[1]) - 1];
  const message = (n, star) => ({
    msgid: `${id}${n}`,
    from: t.participants[0],
    to: ['Me <me@x.example>'],
    cc: [],
    date: t.lastDate,
    unread: false,
    draft: false,
    starred: star,
    snippet,
    hasAttachments: false,
  });
  const messages = t.messageCount === 1 ? [message(1, t.starred)] : [message(1, t.starred), message(2, false), message(3, false)];
  return { thrid: id, subject: t.subject, scope: 'mail', messages };
}

const change = {
  star: (id) => starred.add(id),
  unstar: (id) => starred.delete(id),
  mark_read: (id) => unread.delete(id),
  mark_unread: (id) => unread.add(id),
};

Object.assign(api, {
  accounts: async () => accounts,
  signIn: async (number) => signIn(number, 'google@x.example'),
  signInWays: async () => ({ google: true, appPassword: false }),
  signInAppPassword: async (number, email) => signIn(number, email),
  unsent: async (number) => ({ drafts: number === 1 ? ['Lunch on Sunday', ''] : [], sends: number === 1 ? ['Minutes'] : [], actions: 0 }),
  removeAccount: async (number) => void (accounts = accounts.filter((a) => a.number !== number)),
  settings: async () => [{ ...defaults, appearance }, { login: false, loginPossible: false, language: 'en' }],
  health: async () => ({ lastSuccessAt: now, connected: true, warning: null, pendingBodies: 0, syncBusy: false, pendingOps: 0, failedOps: 0, problem: null }),
  unreadCounts: async () => ({ primary: [...unread].filter((id) => id.startsWith(`${shownAccount()}-`)).length, promotions: Number(q.get('p') ?? 1823), spam: 0 }),
  listThreads: async (view, _cursor, _limit, keep) =>
    threads().filter((t) => (!keep || t.unread || keep.includes(t.thrid)) && (view !== 'starred' || t.starred)),
  getThread: async (id) => thread(id),
  loadBody: async () => ({ remoteCount: 0, spam: false, attachments: [], summaryRoom: null }),
  markRead: async (id) => void unread.delete(id),
  act: async (id, _scope, action) => (change[action]?.(id), ['1']),
  star: async () => {},
  undo: async () => {},
  listDrafts: async () => [],
  threadOpen: async () => {},
  takeTarget: async () => null,
  summary: async () => ({ kind: 'none' }),
  stopSummary: async () => {},
  translationOffer: async () => null,
  userCommands: async () => [[], []],
  userTheme: async () => ({ light: [], dark: [], sizes: [] }),
});
mount(App, { target: document.getElementById('app') });

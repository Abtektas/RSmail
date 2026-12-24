import { acceptFrameMessage } from './frameMessages';

const own = {} as Window;
const ev = (data: unknown, source: unknown = own) => ({ data, source }) as MessageEvent;

test('accepts_only_own_frame_messages', () => {
  expect(acceptFrameMessage(ev({ h: 300 }, {}), own)).toBeNull();
  expect(acceptFrameMessage(ev({ h: '9' }), own)).toBeNull();
  expect(acceptFrameMessage(ev({ h: 1e9 }), own)).toBeNull();
  expect(acceptFrameMessage(ev({ h: 0 }), own)).toBeNull();
  expect(acceptFrameMessage(ev({ h: NaN }), own)).toBeNull();
  expect(acceptFrameMessage(ev({ open: 5, text: 'x' }), own)).toBeNull();
  expect(acceptFrameMessage(ev({ open: 'x'.repeat(4097), text: '' }), own)).toBeNull();
  expect(acceptFrameMessage(ev(null), own)).toBeNull();
  expect(acceptFrameMessage(ev({ h: 300 }), own)).toEqual({ h: 300 });
  expect(acceptFrameMessage(ev({ quotes: 'x' }), own)).toEqual({ quotes: true });
  expect(acceptFrameMessage(ev({ quotes: 1 }, {}), own)).toBeNull();
  expect(acceptFrameMessage(ev({ open: 'https://a.no/x', text: 'https://b.no' }), own)).toEqual({ open: 'https://a.no/x' });
  expect(acceptFrameMessage(ev({ text: 'Hi', hidden: false }), own)).toEqual({ text: 'Hi', hidden: false });
  expect(acceptFrameMessage(ev({ text: 'Hi' }), own)).toEqual({ text: 'Hi', hidden: true });
  expect(acceptFrameMessage(ev({ text: 'Hi' }, {}), own)).toBeNull();
  expect(acceptFrameMessage(ev({ text: 'x'.repeat(8001) }), own)).toBeNull();
  expect(acceptFrameMessage(ev({ text: 5 }), own)).toBeNull();
});

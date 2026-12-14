import { acceptFrameMessage, linkMismatch } from './frameMessages';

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
  expect(acceptFrameMessage(ev({ open: 'https://a.no/x', text: 'y'.repeat(600) }), own)).toEqual({
    open: 'https://a.no/x',
    text: 'y'.repeat(500),
  });
  expect(acceptFrameMessage(ev({ open: 'https://a.no/x', text: null }), own)).toEqual({ open: 'https://a.no/x', text: '' });
});

test('link_text_host_mismatch', () => {
  expect(linkMismatch('www.dnb.no', 'https://evil.example/login')).toBe(true);
  expect(linkMismatch('https://dnb.no/konto', 'https://evil.example/')).toBe(true);
  expect(linkMismatch('dnb.no', 'https://www.dnb.no/konto')).toBe(false);
  expect(linkMismatch('Click here', 'https://evil.example/')).toBe(false);
  expect(linkMismatch('www.dnb.no', 'mailto:a@b.no')).toBe(false);
});

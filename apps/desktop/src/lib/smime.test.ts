import { fireEvent, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { vi } from 'vitest';
import { api, type DraftDto, type Security } from './api';
import { emptyDraft } from './compose';
import Composer from './Composer.svelte';
import PinDialog from './PinDialog.svelte';
import SecurityBar from './SecurityBar.svelte';
import { CANCELLED, explain, withCard } from './smime';
import { strings } from './strings';

vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn(async () => () => {}) }));
Range.prototype.getClientRects ??= () => [] as unknown as DOMRectList;
Range.prototype.getBoundingClientRect ??= () => new DOMRect();

const flush = async () => {
  for (let i = 0; i < 6; i++) {
    await Promise.resolve();
    await tick();
  }
};
const text = strings.smime;
const button = (name: string) => screen.getByRole('button', { name });

afterEach(() => vi.restoreAllMocks());

async function type(pin: string) {
  await fireEvent.input(screen.getByLabelText(text.pin), { target: { value: pin } });
  await fireEvent.click(button(text.unlock));
  await flush();
}

test('a_pin_goes_to_the_card_once_and_only_after_it_was_typed', async () => {
  render(PinDialog);
  const run = vi
    .fn()
    .mockRejectedValueOnce('smime:pin')
    .mockRejectedValueOnce('smime:last-pin')
    .mockResolvedValue('done');
  const result = withCard(run);
  await flush();
  expect(run.mock.calls).toEqual([[{ pin: null, pad: false }]]);
  await type('1111');
  expect(run).toHaveBeenCalledTimes(2);
  expect(screen.getByRole('alert').textContent).toBe(text.problems['last-pin']);
  expect((screen.getByLabelText(text.pin) as HTMLInputElement).value).toBe('');
  await type('2222');
  expect(run).toHaveBeenLastCalledWith({ pin: '2222', pad: false });
  expect(await result).toBe('done');
  expect(screen.queryByRole('dialog')).toBeNull();
});

test('a_reader_with_keys_gets_no_pin_from_the_window', async () => {
  render(PinDialog);
  const run = vi.fn().mockRejectedValueOnce('smime:pin-pad').mockResolvedValue(1);
  const result = withCard(run);
  await flush();
  expect(screen.queryByLabelText(text.pin)).toBeNull();
  await fireEvent.click(button(text.ready));
  await result;
  expect(run).toHaveBeenLastCalledWith({ pin: null, pad: true });
});

test('cancel_and_other_errors_end_it', async () => {
  render(PinDialog);
  const result = withCard(() => Promise.reject('smime:pin'));
  await flush();
  await fireEvent.click(button(strings.cancel));
  await expect(result).rejects.toBe(CANCELLED);
  await expect(withCard(() => Promise.reject('smime:no-card'))).rejects.toBe('smime:no-card');
});

test('every_failure_has_words', () => {
  expect(explain('smime:no-card')).toBe(text.problems['no-card']);
  expect(explain('smime:no-certificate:a@x.com, b@x.com')).toBe(text.noCertificate('a@x.com, b@x.com'));
  expect(explain('smime:card:DeviceMemory')).toBe(text.card('DeviceMemory'));
  expect(explain('offline')).toBe('offline');
});

const locked: Security = { encrypted: true, open: false, signature: null, problem: null };

test('an_encrypted_mail_asks_for_the_pin_only_after_a_click', async () => {
  render(PinDialog);
  const onchange = vi.fn();
  const open = vi.spyOn(api, 'openEncrypted').mockRejectedValue('smime:pin');
  render(SecurityBar, { msgid: '1-1', security: locked, onchange });
  await flush();
  expect(open).toHaveBeenCalledTimes(1);
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(screen.queryByRole('alert')).toBeNull();
  await fireEvent.click(button(text.open));
  await flush();
  open.mockResolvedValue();
  await type('1234');
  expect(open).toHaveBeenLastCalledWith('1-1', { pin: '1234', pad: false });
  expect(onchange).toHaveBeenCalledTimes(1);
});

test('only_an_unknown_issuer_can_be_trusted', () => {
  const signature = { name: 'Ada', email: 'ada@x.com', issuer: 'CA' };
  const show = (trust: NonNullable<Security['signature']>['trust']) => {
    const r = render(SecurityBar, {
      msgid: '1-1',
      security: { ...locked, encrypted: false, open: true, signature: { ...signature, trust } },
      onchange: () => {},
    });
    const offered = screen.queryByRole('button', { name: text.trustSender }) !== null;
    r.unmount();
    return offered;
  };
  expect(show('unknown-issuer')).toBe(true);
  expect(show('good') || show('other-sender') || show('broken') || show('unsupported')).toBe(false);
});

test('a_mail_to_be_signed_is_sent_with_the_pin', async () => {
  vi.spyOn(api, 'saveDraft').mockImplementation(async (d: DraftDto) => ({ ...d, id: d.id ?? '7' }));
  vi.spyOn(api, 'draftClosed').mockResolvedValue();
  vi.spyOn(api, 'onFileDrop').mockResolvedValue(() => {});
  const send = vi.spyOn(api, 'send').mockRejectedValueOnce('smime:pin').mockResolvedValue(['1', 10]);
  render(PinDialog);
  render(Composer, { draft: { ...emptyDraft(), to: ['a@x.com'], sign: true }, onClose: vi.fn() });
  await flush();
  await fireEvent.click(button(text.encrypt));
  expect(screen.getByText(text.encryptNote)).toBeTruthy();
  await fireEvent.click(button(strings.send));
  await flush();
  expect(vi.mocked(api.saveDraft).mock.lastCall?.[0]).toMatchObject({ sign: true, encrypt: true });
  await type('1234');
  expect(send).toHaveBeenLastCalledWith('7', 0, false, { pin: '1234', pad: false });
});

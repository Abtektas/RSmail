import { fireEvent, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { vi } from 'vitest';
import { api } from './api';
import AddressInput from './AddressInput.svelte';

const flush = async () => {
  for (let i = 0; i < 5; i++) {
    await Promise.resolve();
    await tick();
  }
};

/** A chip or a suggestion: name and address are elements of their own. */
const chip = (text: string) => (_: string, e: Element | null) =>
  e?.textContent === text && ['SPAN', 'BUTTON'].includes(e.tagName);

afterEach(() => vi.restoreAllMocks());

test('address_input_makes_chips_and_suggests', async () => {
  const suggest = vi
    .spyOn(api, 'addressSuggestions')
    .mockResolvedValue(['Alice <alice@x.com>', 'alex@x.com']);
  const onchange = vi.fn();
  render(AddressInput, { account: 2, label: 'To', value: [], onchange });
  const input = screen.getByLabelText('To') as HTMLInputElement;

  await fireEvent.input(input, { target: { value: 'al' } });
  await flush();
  expect(suggest).toHaveBeenCalledWith(2, 'al');
  await fireEvent.click(screen.getByText(chip('Alice <alice@x.com>')));
  expect(onchange).toHaveBeenLastCalledWith(['Alice <alice@x.com>']);
  expect(input.value).toBe('');

  await fireEvent.input(input, { target: { value: 'bob@x.com' } });
  await fireEvent.keyDown(input, { key: 'Enter' });
  expect(onchange).toHaveBeenLastCalledWith(['Alice <alice@x.com>', 'bob@x.com']);

  await fireEvent.input(input, { target: { value: 'cem@x.com' } });
  await fireEvent.keyDown(input, { key: ',' });
  expect(onchange).toHaveBeenLastCalledWith(['Alice <alice@x.com>', 'bob@x.com', 'cem@x.com']);
  expect(screen.getAllByRole('listitem')).toHaveLength(3);

  await fireEvent.keyDown(input, { key: 'Backspace' });
  expect(onchange).toHaveBeenLastCalledWith(['Alice <alice@x.com>', 'bob@x.com']);

  await fireEvent.input(input, { target: { value: 'nope@' } });
  await fireEvent.keyDown(input, { key: 'Enter' });
  expect(onchange).toHaveBeenCalledTimes(4); // no chip for invalid text
  expect(input.value).toBe('nope@');
  expect(input.getAttribute('aria-invalid')).toBe('true');
});

test('arrow_keys_pick_a_suggestion', async () => {
  vi.spyOn(api, 'addressSuggestions').mockResolvedValue(['Alice <alice@x.com>', 'alex@x.com']);
  const onchange = vi.fn();
  render(AddressInput, { account: 2, label: 'Cc', value: [], onchange });
  const input = screen.getByLabelText('Cc');
  await fireEvent.input(input, { target: { value: 'al' } });
  await flush();
  await fireEvent.keyDown(input, { key: 'ArrowDown' });
  await fireEvent.keyDown(input, { key: 'ArrowDown' });
  await fireEvent.keyDown(input, { key: 'Enter' });
  expect(onchange).toHaveBeenLastCalledWith(['alex@x.com']);
});

import { fireEvent, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { vi } from 'vitest';
import { api } from './api';
import SignIn from './SignIn.svelte';
import { strings } from './strings';

const text = strings.appPassword;
const flush = async () => {
  for (let i = 0; i < 10; i++) {
    await Promise.resolve();
    await tick();
  }
};
const type = (label: string, value: string) => fireEvent.input(screen.getByLabelText(label), { target: { value } });
const submit = async () => {
  await fireEvent.click(screen.getByText(text.submit));
  await flush();
};

afterEach(() => vi.restoreAllMocks());

test('without_a_google_client_file_the_app_password_is_asked_for', async () => {
  vi.spyOn(api, 'signInWays').mockResolvedValue({ google: false, appPassword: false, microsoft: null });
  const signIn = vi.spyOn(api, 'signInAppPassword').mockResolvedValue({ number: 1, email: 'u@example.com', open: true });
  const onsignedin = vi.fn();
  render(SignIn, { onsignedin });
  await flush();
  expect(screen.queryByText(strings.signInButton)).toBeNull();

  await type(text.email, 'u@example.com');
  await type(text.password, 'abcd efgh ijkl mnop');
  await submit();
  expect(signIn).toHaveBeenCalledWith(null, 'u@example.com', 'abcd efgh ijkl mnop');
  expect(onsignedin).toHaveBeenCalledWith({ number: 1, email: 'u@example.com', open: true });
  expect(screen.getByLabelText<HTMLInputElement>(text.password).value).toBe('');
});

test('with_a_google_client_file_both_ways_are_offered', async () => {
  vi.spyOn(api, 'signInWays').mockResolvedValue({ google: true, appPassword: false, microsoft: null });
  render(SignIn, { onsignedin: vi.fn() });
  await flush();
  expect(screen.queryByLabelText(text.password)).toBeNull();
  await fireEvent.click(screen.getByText(text.use));
  expect(screen.getByLabelText(text.password)).toBeTruthy();
  await fireEvent.click(screen.getByText(text.useGoogle));
  expect(screen.queryByLabelText(text.password)).toBeNull();

  vi.spyOn(api, 'signIn').mockRejectedValue('missing-client-secret');
  await fireEvent.click(screen.getByText(strings.signInButton));
  await flush();
  expect(screen.getByRole('alert').textContent).toBe(strings.signInErrors['missing-client-secret']);
});

test('a_refusal_is_explained_and_can_be_corrected', async () => {
  vi.spyOn(api, 'signInWays').mockResolvedValue({ google: false, appPassword: false, microsoft: null });
  const signIn = vi.spyOn(api, 'signInAppPassword');
  render(SignIn, { onsignedin: vi.fn() });
  await flush();
  await type(text.email, 'u@example.com');
  await type(text.password, 'x');
  for (const [code, shown] of [
    ['password-rejected', strings.signInErrors['password-rejected']],
    ['not-an-app-password', strings.signInErrors['not-an-app-password']],
    ['other-account:anna@example.com', strings.otherAccount('anna@example.com')],
    ['imap error: busy', 'imap error: busy'],
  ]) {
    signIn.mockRejectedValueOnce(code);
    await submit();
    expect(screen.getByRole('alert').textContent).toBe(shown);
  }
  expect(screen.getByLabelText<HTMLInputElement>(text.password).value).toBe('x');
});

test('while_the_check_runs_the_button_keeps_the_focus_and_does_nothing', async () => {
  vi.spyOn(api, 'signInWays').mockResolvedValue({ google: false, appPassword: false, microsoft: null });
  const signIn = vi.spyOn(api, 'signInAppPassword').mockReturnValue(new Promise(() => {}));
  render(SignIn, { onsignedin: vi.fn() });
  await flush();
  await type(text.email, 'u@example.com');
  await type(text.password, 'abcdefghijklmnop');
  const button = screen.getByText<HTMLButtonElement>(text.submit);
  button.focus();
  await submit();
  expect(button.textContent).toBe(text.checking);
  expect(document.activeElement).toBe(button);
  await fireEvent.click(button);
  expect(signIn).toHaveBeenCalledTimes(1);
});

test('the_app_password_can_be_chosen_while_google_waits', async () => {
  vi.spyOn(api, 'signInWays').mockResolvedValue({ google: true, appPassword: false, microsoft: null });
  let fail = (_: string) => {};
  vi.spyOn(api, 'signIn').mockReturnValue(new Promise((_, no) => (fail = no)));
  render(SignIn, { onsignedin: vi.fn() });
  await flush();
  expect(document.activeElement).toBe(screen.getByText(strings.signInButton));
  await fireEvent.click(screen.getByText(strings.signInButton));
  await flush();
  expect(screen.getByText(strings.signingIn)).toBeTruthy();
  await fireEvent.click(screen.getByText(text.use));
  await fireEvent.click(screen.getByText(text.useGoogle));
  // The attempt the user left fails later: not the business of the new one.
  fail('sign-in timed out');
  await flush();
  expect(screen.queryByRole('alert')).toBeNull();
  expect(document.activeElement).toBe(screen.getByText(strings.signInButton));
});

test('google_cannot_be_chosen_while_the_app_password_is_checked', async () => {
  vi.spyOn(api, 'signInWays').mockResolvedValue({ google: true, appPassword: true, microsoft: null });
  let refuse = (_: string) => {};
  vi.spyOn(api, 'signInAppPassword').mockReturnValue(new Promise((_, no) => (refuse = no)));
  render(SignIn, { onsignedin: vi.fn() });
  await flush();
  await type(text.email, 'u@example.com');
  await type(text.password, 'abcdefghijklmnop');
  await submit();
  await fireEvent.click(screen.getByText(text.useGoogle));
  refuse('password-rejected');
  await flush();
  expect(screen.getByRole('alert').textContent).toBe(strings.signInErrors['password-rejected']);
});

test('microsoft_is_asked_with_the_registration_of_the_organisation', async () => {
  vi.spyOn(api, 'signInWays').mockResolvedValue({ google: true, appPassword: false, microsoft: null });
  const signIn = vi.spyOn(api, 'signInMicrosoft').mockRejectedValueOnce('needs-admin:65001');
  const onsignedin = vi.fn();
  render(SignIn, { onsignedin });
  await flush();
  await fireEvent.click(screen.getByText(strings.microsoft.use));
  await type(strings.microsoft.client, 'app-id');
  await type(strings.microsoft.tenant, 'company.example');
  await fireEvent.click(screen.getByText(strings.microsoft.submit));
  await flush();
  expect(signIn).toHaveBeenCalledWith(null, { client: 'app-id', tenant: 'company.example' });
  expect(screen.getByRole('alert').textContent).toBe(strings.needsAdmin('65001'));

  const account = { number: 1, email: 'u@company.example', open: true };
  signIn.mockResolvedValueOnce(account);
  await fireEvent.click(screen.getByText(strings.microsoft.submit));
  await flush();
  expect(onsignedin).toHaveBeenCalledWith(account);
});

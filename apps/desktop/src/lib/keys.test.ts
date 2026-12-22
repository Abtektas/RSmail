import { typingIn } from './keys';

test('shortcuts_skip_editors', () => {
  const div = document.createElement('div');
  expect(typingIn(div)).toBe(false);
  div.contentEditable = 'true';
  document.body.appendChild(div);
  const inner = document.createElement('p');
  div.appendChild(inner);
  // jsdom does not compute isContentEditable; fake it the way a browser reports it.
  Object.defineProperty(inner, 'isContentEditable', { value: true });
  expect(typingIn(inner)).toBe(true);
  expect(typingIn(document.createElement('input'))).toBe(true);
  expect(typingIn(document.createElement('textarea'))).toBe(true);
  expect(typingIn(null)).toBe(false);
});

import { linkTarget, visible } from './linkTarget';

test('shows_real_host', () => {
  expect(linkTarget('https://dnb.no@evil.example/login')?.host).toBe('evil.example');
  expect(linkTarget('https://evil.example:8443/x')?.host).toBe('evil.example:8443');
  // Cyrillic "а": shown as punycode, not as a look-alike.
  expect(linkTarget('https://\u0430pple.com/')?.host).toBe('xn--pple-43d.com');
});

test('shown_url_is_the_opened_url_without_bidi_or_control_characters', () => {
  const t = linkTarget('https://a.example/\u202Egpj.exe\n?q=\u200B')!;
  expect(t.shown).toBe(t.url);
  expect(t.url).toBe('https://a.example/%E2%80%AEgpj.exe?q=%E2%80%8B');
  expect(visible('a\u202Eb\u0007c\u2066')).toBe('a[U+202E]b[U+0007]c[U+2066]');
});

test('mail_links_list_every_recipient', () => {
  const t = linkTarget('mailto:a@b.no?subject=hi&cc=c@d.no&BCC=e%E2%80%AE@f.no')!;
  expect(t.kind).toBe('mail');
  expect(t.host).toBe('a@b.no, c@d.no, e[U+202E]@f.no');
});

test('mail_domains_show_as_punycode', () => {
  expect(linkTarget('mailto:x@%D0%B0pple.com?cc=y@\u0430pple.com')?.host).toBe('x@xn--pple-43d.com, y@xn--pple-43d.com');
});

test('other_schemes_are_refused', () => {
  for (const url of ['file:///etc/passwd', 'javascript:alert(1)', 'data:text/html,x', 'tel:123', 'not a url', 'https://']) {
    expect(linkTarget(url)).toBeNull();
  }
});

import { strings } from './strings';

/** What to show for a failed sign-in: Rust sends a code for the ones it knows. */
export function signInError(e: unknown): string {
  const code = String(e);
  const other = 'other-account:';
  if (code.startsWith(other)) return strings.otherAccount(code.slice(other.length));
  const admin = 'needs-admin:';
  if (code.startsWith(admin)) return strings.needsAdmin(code.slice(admin.length));
  return strings.signInErrors[code as keyof typeof strings.signInErrors] ?? code;
}

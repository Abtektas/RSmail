/** Every UI string. English only for now (spec §3). */
export const strings = {
  appName: 'RSmail',
  signInTitle: 'Read your Gmail without the noise',
  signInButton: 'Sign in with Google',
  signingIn: 'Waiting for Google in your browser…',
  missingClientSecret:
    'No Google client secret found at ~/.config/mailclient/client_secret.json. See docs/setup-gcp.md to create one.',
  signedInAs: (email: string) => `Signed in as ${email}`,
  signedOut: 'You were signed out of Google.',
  signInAgain: 'Sign in again',
  syncBusy: 'Another RSmail process is syncing this mailbox.',
  initialSync: 'Downloading your mailbox…',
  searchPlaceholder: 'Search or ask',
  loadingBody: 'Downloading this message…',
  bodyFailed: 'Could not download this message.',
  retry: 'Retry',
  fromGmail: 'From Gmail',
} as const;

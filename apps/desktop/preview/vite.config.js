// The window in a browser with made-up mail: no Tauri, no account.
// `npm run mock`, then http://localhost:1430/preview/
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { svelte } from '@sveltejs/vite-plugin-svelte';

const app = fileURLToPath(new URL('..', import.meta.url));
const frame = readFileSync(new URL('../../../crates/core/src/render/frame.js', import.meta.url), 'utf8');
const text = '<p>The boat house needs a new roof before the winter, and the board has asked three firms for a price.</p>'.repeat(12);
const mail = `<!doctype html><body style="font:16px sans-serif;background:#fff;margin:12px">${text}<script>${frame}</script>`;

const mailPages = {
  name: 'mail-pages',
  enforce: 'pre',
  transform(code, id) {
    if (id.endsWith('MessageFrame.svelte')) return code.replace('mail://localhost/msg/', '/mail/');
  },
  configureServer(server) {
    server.middlewares.use((req, res, next) => {
      if (!req.url.startsWith('/mail/')) return next();
      res.setHeader('content-type', 'text/html');
      res.end(mail);
    });
  },
};

export default {
  configFile: false,
  root: app,
  plugins: [mailPages, svelte()],
  server: { port: 1430, strictPort: true },
};

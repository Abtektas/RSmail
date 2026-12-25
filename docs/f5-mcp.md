# F5: read-only MCP server

`apps/mcp` (binary `roligmail-mcp`) lets an MCP client such as Claude search and
read the mail that Roligmail has already synced. It speaks MCP over stdio, using
the official Rust SDK [`rmcp`](https://github.com/modelcontextprotocol/rust-sdk).

## What it can and cannot do

It opens `mail.db` read-only and reads downloaded bodies from `blobs/`. It has
no tool that writes, sends, marks read, downloads or uses the network, it never
migrates the database, and it does not touch the Keychain.

## Tools

Ids are decimal strings, because they do not fit a JSON number.

| Tool | Arguments | Returns |
|---|---|---|
| `search_mail` | `query`, `limit`, `offset`, `include_spam_trash` | One hit per thread: thread id, message id, date, sender, subject, snippet |
| `read_thread` | `thread_id`, `limit`, `offset`, `body_offset`, `include_spam_trash` | Messages, oldest first, with plain-text bodies, and the words of a body that the HTML version does not have |
| `list_attachments` | `thread_id`, `limit`, `offset`, `include_spam_trash` | File name, type, size, message id. Never the content |

The query syntax is the local search of the app: words, `"phrases"`, `from:`,
`to:`, `subject:`, `has:attachment`, `is:unread`, `is:starred`. Operators that
only Gmail understands are an error, not an empty result. With `include_spam_trash`, `in:spam` and
`in:trash` search that folder alone.

## Limits (defaults chosen here)

| What | Limit |
|---|---|
| Search hits per call | 20, at most 50 |
| Search window (`offset` + `limit`) | the 500 best local hits |
| Query length | 500 characters |
| Messages per `read_thread` call | 5, at most 10 |
| Body characters per message | 6000; `body_offset` reads on |
| Attachments per call | 50, at most 100 |
| Recipients per `to` / `cc` | 20 |
| Names, addresses, subjects, file names | 300 characters |

A body that is not downloaded is reported as `not_downloaded`. Its attachments
are not known yet, so `list_attachments` names the message instead.

## Threat model

Mail is written by strangers and can carry text that tries to steer the model
(prompt injection).

| Risk | Defence |
|---|---|
| Instructions inside a mail | Every mail value sits under `untrusted_mail`, next to a notice; tool descriptions and server instructions say the same |
| Mail text faking the structure of a result | The result is one JSON document, so mail text stays inside a string |
| Hidden text (zero-width, bidi, Unicode tags) and terminal controls | Removed from every mail value |
| Text part that says something else than the HTML the user sees | `differs_from_html` gives a warning, the number of words that only the text part has, and the first 20 |
| Text that the HTML has but hides with CSS | `hidden_in_html` gives the same for those words |
| Active HTML | Only plain text is returned, never the HTML body |
| Forged sender address | `address` comes only from the structured sender field; a display name is never parsed for one |
| Junk and deleted mail | Left out unless `include_spam_trash` is true |
| Changing the mailbox | Read-only SQLite connection, no write or network code path, no temp-file clean-up in `blobs/` |
| Leaks through logs | The server logs no subject, address or body |

What remains: the model reads the mail, and a client that also has tools able
to send data out can be talked into using them. The server cannot prevent
that; keep such tools behind confirmation. Everything a tool returns reaches
the model provider of the client.

## Known limits

- `differs_from_html` compares words, not their order. Harmless mail often has
  such words too, for example "view this mail in your browser".
- `hidden_in_html` knows the usual ways to hide text (`display: none`,
  `visibility`, `opacity`, no height) in `style` attributes and simple CSS
  rules. It does not notice tiny letters, letters in the colour of the
  background, or rules inside `@media`. In a test with 4,073 real HTML mails,
  19% had such words, mostly the preview line of a newsletter.
- Removing invisible characters also splits some emoji sequences and drops the
  zero-width non-joiner that some scripts use.
- The first account only, also when the app has more. Changes in step 5 of [F7](f7-accounts.md).

## Test plan

Synthetic mail only, in a temporary data directory.

- Tools and limits: paging, caps, truncation, Spam and Trash, a body not yet
  downloaded, a wrong schema version, a missing database.
- A hostile mail: injected instructions, forged address in the display name,
  invisible and control characters, HTML only, a fake end of data.
- End to end over stdio: initialize, list tools, call each tool.

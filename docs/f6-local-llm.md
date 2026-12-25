# F6: local mail summaries (feature note)

Status: requested on 2026-12-22. **On the Mac: written on 2026-12-23** with Apple's own model (option A), see [the first version](#first-version-on-the-mac). **On Linux: planned, not started**, together with translation: see [Linux: translation and summaries](#linux-translation-and-summaries). On Windows, for which there is no Roligmail yet, a small model inside Roligmail (option B), optional and chosen at installation; which model is decided by measurement. Background and the first model evaluation: [design §13](2026-12-10-gmail-client-design.md).

## Request

Summarise mail with a model that runs on the Mac: Apple's own model, or a very small one that ships with Roligmail and only summarises. The user should not have to install or run anything else.

A summary is **one or two sentences**: a quick overview of who wants what, so the user can decide whether to open the mail. It does not have to hold every detail.

This changes the earlier plan, in which Ollama is the provider.

## Rules that stay

- Mail content never leaves the machine. Apple's Private Cloud Compute model is therefore out, also as a fallback.
- The UI never waits for the model. Only new and opened messages are summarised.
- The model gets no tools, and its output is shown as plain text: a mail can contain instructions meant for the model.
- Summaries are stored in their own table with a version, so they can be made again.

## Options

| | A. Apple on-device | B. Gemma 4 E2B in the app | C. Fine-tuned 270M model | D. Ollama (earlier plan) |
|---|---|---|---|---|
| Download by Roligmail | none | about 3.4 GB (Q4) | about 0.3 GB, estimate | none, but the user installs Ollama and a 6.6 GB model |
| Memory | managed by macOS | about 2.3 GB while running | small, not measured | about 3.9 GB while running (e4b) |
| Turkish, Norwegian, English | supported | measured | needs training for each | measured |
| Quality in our evaluation | main point 42 of 45, 5 errors in 45 | coverage 0.83, 3 errors in 45 | not measured, likely the weakest | coverage 0.94, 1 error in 45 (e4b) |
| Main work | Swift bridge | inference engine, download, unloading | training data and training | HTTP client |
| Main risk | not on every Mac; changes with macOS | size and memory pressure | wrong or invented facts | an extra app for the user |

The figures for B and D are from the evaluation of 2026-12-17, which ran both models through Ollama. An embedded engine has to be measured again.

## First version on the Mac

**Measured on 2026-12-23** with the 45 masked messages (15 each in Turkish, Norwegian and English), blind grading:

| | Apple's model | Gate |
|---|---|---|
| Main point right | 42 | |
| Sender and main point right | 40 | 41 |
| Something wrong or invented | 5 (Turkish 0, Norwegian 2, English 3) | 3 |
| Right language, at most two sentences | 45 | 45 |
| Refused | 0 | |
| Time, median | 1.4 s | |

- It misses the gate by a little. The same graders found 6 errors for Gemma 4 E2B. Decision of the user: build it, and mark each summary as possibly wrong.
- The first prompt (the one for Gemma) failed. The result above needs cleaned text, a guided answer with the fields `sender` and `summary`, and greedy sampling. That prompt was chosen on the same 45 messages, so **measure again with new messages before a release**, also because hidden text is now left out.

**Decisions**

- Above the opened mail only, not in the list or in notifications. One for each message, in the language of the mail.
- Only for mails of 300 letters or more in English, Norwegian Bokmål or Turkish, the languages that were measured. Never for spam or drafts.
- The card has its full height as soon as the mail opens, so that the mail does not move when the summary comes. Whether one will come is a guess from the stored mail (`expects_summary`), as the text that WebKit shows is known only later. On 300 recent real mails (2026-12-25) the guess was right for 283; for 10 the card closed again, for 6 it came late, and 1 sent no text.
- A mail that gets no summary shows no card. If the model gives no answer, one line in the card says so: closing it would move the mail. The setting is on at first; off makes none and shows none.
- Settings > Summaries has: when (on opening, on request, off), the length, the shortest mail, and the language. The choices for length and shortest mail are kept with a summary, so a change makes it again.
- A summary in the user's own language is made in the language of the mail and then translated by macOS. Asked to write in another language (2026-12-24, 4 made-up mails, 3 languages), the model stayed in the language of the mail in 4 of 8 cases, and one Turkish summary had a month that was not in the mail.
- A mail can hold text that its reader cannot see but a model would follow. So the model gets only what WebKit shows: the script of the mail frame (`render/frame.js`) walks the laid out page and sends that text to the window. Text over a picture or a gradient is left out, as its colour cannot be compared. Not found: text under something else. Rebuilding the CSS rules in Rust was tried first and dropped: it missed many ways to hide text, and a long selector could crash the app. The model has no tools and its answer is shown as plain text.
- Folded history is not part of what is shown, so it is not summarised. A mail that opens already translated gets only a kept summary.
- `summaries.version` is the version of our prompt and text (`summary::VERSION`), not of the model: macOS does not tell when its model changes.
- One summary at a time; closing the mail stops it.

**Where:** `apple-bridge` (Swift), `core/src/summary.rs`, `store/summaries.rs` (migration 11), `src-tauri/src/summary.rs`, `Summary.svelte`, `render/frame.js`. `cargo test -p roligmail-core --test summary_macos -- --ignored --nocapture` runs the real model on made-up mails; `--test frame_text -- --ignored` runs the frame script in WebKit.

## Apple's model, checked on 2026-12-22

- `SystemLanguageModel` in the Foundation Models framework. Each Mac has one of two variants: AFM Core (3 billion parameters, 4K to 8K tokens of context) or AFM Core Advanced (20 billion, 8K). Apple lists more storage for Macs with M3 or later and at least 12 GB of memory, which points to the larger variant there; read `variant` at run time.
- `supportedLanguages` on macOS 27.3 contains `tr-TR`, `nb-NO` and English.
- On the development Mac (M4, 16 GB, macOS 27.3) the model reported `modelNotReady` at first, and was ready on 2026-12-23 (AFM Core Advanced, 8192 tokens) after Siri was turned on. Apple names a download in progress as the usual cause, and also requires the device and Siri languages to match.
- It needs an availability check at each start, and long threads must be cut to fit the context.
- Apple's guardrails check input and output, so some mails may be refused. "No summary" must be a normal state.
- The model changes with macOS updates: keep the evaluation set and run it again after one.
- It is a Swift-only API. Either a small Swift library of our own or a crate such as `foundation-models` (0.12.4, not reviewed).

## Proposed order

1. **Measure.** (Done.) Run the 45-message evaluation set through Apple's model. Nothing is built before this. Gate, checked for each language:
   - The main point is right: who writes, and what they want or report. Proposed limit: 41 of 45.
   - Nothing is invented or wrong: at most 3 of 45, as with E2B.
   - At most two sentences, in the right language.

   Coverage of all facts, the main figure of the first evaluation, is recorded but no longer decides.
2. **First version with A.** (Done, without a provider interface: there is one provider.) `core::ai` with one provider, the summary table, a summary above an opened message, a setting to turn it off. No summary on a Mac without the model.
3. **Then decide on B for the Mac.** Only if Apple's model misses the gate or too many Macs lack it. The model file is downloaded on request and is not part of the app bundle.
4. **C only as an experiment,** if B turns out too heavy. Llama.cpp and the summary table from the earlier steps can be reused.

D stays possible as an advanced setting, since the provider is only a URL. It is not needed for the request.

## Linux: translation and summaries

Status: planned on 2026-12-25, not started. The maintainer takes it up after Microsoft 365 mail and S/MIME encryption. Pull requests are welcome before that; open an issue first, so that nobody does the work twice.

Roligmail runs on Linux, but macOS makes the translations and summaries, so Linux has neither. Both should come from **a model that runs on the user's own computer**. A cloud service would send mail out, which the [rules](#rules-that-stay) exclude.

**Proposed start: option D**, a server the user already runs on this computer, such as Ollama. It needs an HTTP client but no engine and no model download in Roligmail, so it is the smallest first step. The user has to install the server and a model and needs enough memory, so it is off until they set it up. Option B, [below](#option-b-a-model-inside-roligmail), needs no other program and can follow behind the same interface.

### Where to start in the code

| Place | Today | Needed |
|---|---|---|
| `crates/apple-bridge/src/stand_in.rs` | Answers "unsupported" to everything on Linux | Stays the answer when no model is set up |
| `crates/core/src/summary.rs` | `model()` and `with_macos()` go straight to the bridge | A choice of provider. `MailService::summarize_message` already takes the summariser as a closure |
| `crates/core/src/translate.rs` | `availability()` and `with_macos()` go straight to the bridge | The same. `MailService::translate_message` takes the translator as a closure |
| `language_of()` in `translate.rs` | Asks macOS; on Linux there is never an answer | A detector that works offline. **Do this first:** without a language, a mail gets neither a translation nor a summary |
| `apps/desktop/src-tauri/src/summary.rs`, `translation.rs` | Call `with_macos` | Call the chosen provider |
| `apps/desktop/src/lib/settings/Settings.svelte` | Hides both settings pages on Linux | Show them, with the address of the server and the model |
| `apps/desktop/src/lib/strings.ts` | Texts name macOS, Apple and "this Mac" | Texts for Linux |

### What it has to do

- Connect to this computer only (loopback) and follow no redirect. Check this in the core, not only in the window. A model that the server itself runs in the cloud must not be used: Ollama offers such models too.
- Without a server or a model, everything else works as today, and no error is shown over a mail.
- A translator gets a list of texts and must return as many, in the same order. Texts with links have numbered tags (`<x1>…</x1>`) in them; `render/translate.rs` handles an answer that loses them.
- Closing the mail stops the work (`Cancel`), and the UI never waits for the model.
- Kept summaries and translations carry a version (`VERSION` in both files). It must also tell providers and models apart, or a change of model keeps showing the old text.
- A mail can hold instructions for the model. The model gets no tools, and its answer is shown as text, never as markup. A summary uses only the text that the frame script (`render/frame.js`) reports as visible. Its test runs in WebKit on macOS only, so check it in WebKitGTK.
- Logs hold no mail text and no answer of the model ([CONTRIBUTING.md](../CONTRIBUTING.md#logs)).

### Not known yet

- How good a local model translates: only summaries were measured. Measure Turkish, Norwegian and English before choosing a default model.
- The 45 messages of the evaluation come from real mail and are not in the repository. A contributor needs made-up mails; the maintainer can run the evaluation.
- Speed and memory on a usual Linux computer without a GPU.

## Option B: a model inside Roligmail

For Windows, and for Linux as a later step. Windows first needs a version of Roligmail itself.

**One engine for both systems** inside Roligmail (llama.cpp, for example through the `llama-cpp-2` crate), with one model and one set of prompts.

Gemma 4 E2B is large for a feature that only summarises, so smaller models are measured first. All of these are downloads of a Q4 file; sizes, licences and languages are from Hugging Face on 2026-12-22:

| Model | Download | Licence | Turkish and Norwegian | Measured by us |
|---|---|---|---|---|
| Gemma 3 1B | 0.81 GB | Gemma terms | not listed on the page read | no |
| EuroLLM 1.7B | 1.05 GB | Apache 2.0 | both listed | no |
| Ministral 3 3B | 2.15 GB | Apache 2.0 | neither among its 11 listed languages | no |
| Gemma 4 E2B | about 3.4 GB | Apache 2.0 | yes, in our evaluation | coverage 0.83, 3 errors in 45 |

- **First candidate: EuroLLM 1.7B**, then Gemma 3 1B. Same 45 messages and same gate as for Apple's model. The smallest one that passes is used; if none does, Gemma 4 E2B.
- Missing details are fine in an overview, which helps the small models. A wrong summary is worse than none, so the limit on errors is not raised to save space.
- Left out: Tiny Aya 3.35B (non-commercial licence), Salamandra 2B (lists only Nynorsk, no Turkish), Borealis 1B (Norwegian only).
- The GPU is used where possible, otherwise the CPU. Speed on a CPU is not measured.

**Optional at installation.** The model is never part of the installer file.

- Windows: a checkbox in the installer, "Mail summaries (downloads about N GB)", off by default. It only records the choice; Roligmail downloads the file at its first start, with progress, resume and a checksum.
- Linux packages have no such page, so Roligmail asks the same question at its first start.
- The settings can turn it on later, or off, which also deletes the file.
- With too little memory: no summary, or a server of the user's own (option D).

Looked at and not proposed as the base:

- **Phi Silica** (built into Windows): needs a Copilot+ PC or a recent NVIDIA or AMD GPU with at least 6 GB, not a CPU. The only language list found (Microsoft, December 2024) has neither Turkish nor Norwegian. It could be added later as a second provider.
- **Foundry Local** (Microsoft; Windows, Linux and macOS, with a Rust SDK): would save us the engine and the download code. Gemma was not confirmed in its catalogue. Compare it with llama.cpp before writing engine code.
- **Linux** has no model of its own that an app can rely on.

`core::ai` therefore gets a provider interface when the second provider is written, not before. The Linux work above is that second provider.

## Sources

- [Detecting available Apple Foundation Models](https://developer.apple.com/documentation/foundationmodels/detecting-available-apple-foundation-models)
- [Apple Intelligence requirements and languages](https://support.apple.com/en-us/121115)
- [Improving the safety of generative model output](https://developer.apple.com/documentation/foundationmodels/improving-the-safety-of-generative-model-output)
- [EuroLLM 1.7B](https://huggingface.co/utter-project/EuroLLM-1.7B-Instruct), [Gemma 3 1B](https://huggingface.co/google/gemma-3-1b-it), [Ministral 3 3B](https://huggingface.co/mistralai/Ministral-3-3B-Instruct-2512), [Gemma 4 E2B](https://huggingface.co/google/gemma-4-E2B-it)
- [Gemma 4 E2B GGUF sizes (third party)](https://huggingface.co/unsloth/gemma-4-E2B-it-GGUF)
- [Phi Silica requirements](https://learn.microsoft.com/en-us/windows/ai/apis/phi-silica), [Phi Silica languages (2024)](https://blogs.windows.com/windowsexperience/2024/12/06/phi-silica-small-but-mighty-on-device-slm/)
- [Foundry Local](https://devblogs.microsoft.com/foundry/foundry-local-ga/), [its Rust SDK](https://docs.rs/crate/foundry-local-sdk/1.2.2)
- [Gemma 3 270M](https://developers.googleblog.com/en/introducing-gemma-3-270m/)

# F6: local mail summaries (feature note)

Status: requested on 2026-12-22, not started. **Decided:** on the Mac, Apple's own model (option A). On Linux and Windows, a small model inside Roligmail (option B), optional and chosen at installation; which model is decided by measurement. Options and a proposed order; the full plan follows when F6 starts. Background and the first model evaluation: [design §13](2026-12-10-gmail-client-design.md).

## Request

Summarise mail with a model that runs on the Mac: Apple's own model, or a very small one that ships with Roligmail and only summarises. The user should not have to install or run anything else.

A summary is **one or two sentences**: a quick overview of who wants what, so the user can decide whether to open the mail. It does not have to hold every detail.

This changes the earlier plan, in which Ollama is the provider.

## Rules that stay

- Mail content never leaves the machine. Apple's Private Cloud Compute model is therefore out, also as a fallback.
- The UI never waits for the model. Only new and opened messages are summarised.
- The model gets no tools, and its output is shown as plain text: a mail can contain instructions meant for the model.
- Summaries are stored in their own table with the model and its version, so they can be made again.

## Options

| | A. Apple on-device | B. Gemma 4 E2B in the app | C. Fine-tuned 270M model | D. Ollama (earlier plan) |
|---|---|---|---|---|
| Download by Roligmail | none | about 3.4 GB (Q4) | about 0.3 GB, estimate | none, but the user installs Ollama and a 6.6 GB model |
| Memory | managed by macOS | about 2.3 GB while running | small, not measured | about 3.9 GB while running (e4b) |
| Turkish, Norwegian, English | supported | measured | needs training for each | measured |
| Quality in our evaluation | **not measured** | coverage 0.83, 3 errors in 45 | not measured, likely the weakest | coverage 0.94, 1 error in 45 (e4b) |
| Main work | Swift bridge | inference engine, download, unloading | training data and training | HTTP client |
| Main risk | not on every Mac; changes with macOS | size and memory pressure | wrong or invented facts | an extra app for the user |

The figures for B and D are from the evaluation of 2026-12-17, which ran both models through Ollama. An embedded engine has to be measured again.

## Apple's model, checked on 2026-12-22

- `SystemLanguageModel` in the Foundation Models framework. Each Mac has one of two variants: AFM Core (3 billion parameters, 4K to 8K tokens of context) or AFM Core Advanced (20 billion, 8K). Apple lists more storage for Macs with M3 or later and at least 12 GB of memory, which points to the larger variant there; read `variant` at run time.
- `supportedLanguages` on macOS 27.3 contains `tr-TR`, `nb-NO` and English.
- On the development Mac (M4, 16 GB, macOS 27.3) the model reported `modelNotReady`, so **no summary has been produced with it yet**. Apple names a download in progress as the usual cause, and also requires the device and Siri languages to match.
- It needs an availability check at each start, and long threads must be cut to fit the context.
- Apple's guardrails check input and output, so some mails may be refused. "No summary" must be a normal state.
- The model changes with macOS updates: keep the evaluation set and run it again after one.
- It is a Swift-only API. Either a small Swift library of our own or a crate such as `foundation-models` (0.12.4, not reviewed).

## Proposed order

1. **Measure.** Run the 45-message evaluation set through Apple's model. Nothing is built before this. Gate, checked for each language:
   - The main point is right: who writes, and what they want or report. Proposed limit: 41 of 45.
   - Nothing is invented or wrong: at most 3 of 45, as with E2B.
   - At most two sentences, in the right language.

   Coverage of all facts, the main figure of the first evaluation, is recorded but no longer decides.
2. **First version with A.** `core::ai` with one provider, the summary table, a summary above an opened message, a setting to turn it off. No summary on a Mac without the model.
3. **Then decide on B for the Mac.** Only if Apple's model misses the gate or too many Macs lack it. The model file is downloaded on request and is not part of the app bundle.
4. **C only as an experiment,** if B turns out too heavy. Llama.cpp and the summary table from the earlier steps can be reused.

D stays possible as an advanced setting, since the provider is only a URL. It is not needed for the request.

## Linux and Windows

Roligmail runs on macOS only today. Before any summary there, these need a version for each system: the credential store (`auth/secrets.rs` uses the macOS Keychain), the data folder (`service.rs`), and notifications and wake (`platform/`).

**Option B for both.** One engine inside Roligmail (llama.cpp, for example through the `llama-cpp-2` crate), one model and one set of prompts for two systems.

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

`core::ai` therefore gets a provider interface when the second provider is written, not before. Order: the Mac version first, then the port of Roligmail itself, then this.

## Open questions

- Where the summary shows: above the open message, in the list, in the notification.
- One summary for each message or for the whole thread.
- The language of the summary: that of the mail (as evaluated) or always the user's.

## Sources

- [Detecting available Apple Foundation Models](https://developer.apple.com/documentation/foundationmodels/detecting-available-apple-foundation-models)
- [Apple Intelligence requirements and languages](https://support.apple.com/en-us/121115)
- [Improving the safety of generative model output](https://developer.apple.com/documentation/foundationmodels/improving-the-safety-of-generative-model-output)
- [EuroLLM 1.7B](https://huggingface.co/utter-project/EuroLLM-1.7B-Instruct), [Gemma 3 1B](https://huggingface.co/google/gemma-3-1b-it), [Ministral 3 3B](https://huggingface.co/mistralai/Ministral-3-3B-Instruct-2512), [Gemma 4 E2B](https://huggingface.co/google/gemma-4-E2B-it)
- [Gemma 4 E2B GGUF sizes (third party)](https://huggingface.co/unsloth/gemma-4-E2B-it-GGUF)
- [Phi Silica requirements](https://learn.microsoft.com/en-us/windows/ai/apis/phi-silica), [Phi Silica languages (2024)](https://blogs.windows.com/windowsexperience/2024/12/06/phi-silica-small-but-mighty-on-device-slm/)
- [Foundry Local](https://devblogs.microsoft.com/foundry/foundry-local-ga/), [its Rust SDK](https://docs.rs/crate/foundry-local-sdk/1.2.2)
- [Gemma 3 270M](https://developers.googleblog.com/en/introducing-gemma-3-270m/)

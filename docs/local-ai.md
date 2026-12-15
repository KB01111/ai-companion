# Local AI (Unsloth models)

**Settings → Providers → Local AI** runs an open model on this PC, with no account, no usage fees and nothing sent
anywhere. It is optional: nothing is downloaded or started until you choose **Set up for me**.

## What "Set up for me" does

1. Downloads the **llama.cpp** server (MIT, the engine [Unsloth Studio](https://unsloth.ai/docs/new/studio) itself uses
   to serve GGUF models) and **one model** from [Unsloth's GGUF builds](https://huggingface.co/unsloth) on Hugging
   Face. The default is _Qwen3 4B Instruct_ (2.5 GB, Apache-2.0); _Qwen3.5 2B_ (1.3 GB) and _Qwen3.5 9B_ (5.7 GB) can be chosen
   instead or added later. Only models that can run the agent are listed: Prime's own prompt needs a window of about
   40,000 tokens or more, which rules out models trained for less (Qwen3 1.7B and 8B, for example).
2. Checks everything against SHA-256 digests compiled into the app
   ([`local-ai.lock.json`](../src-tauri/local-ai.lock.json)): the release archive, every file taken from it, and each
   model. Models are fetched from a fixed Hugging Face **commit**, so a URL cannot start serving different bytes.
3. Starts `llama-server` hidden, inside a job object (it ends with the app), listening on `127.0.0.1` only, with its web
   page and slot monitor off and thinking mode off.
4. Saves a generated client key as the Local AI provider's key in Credential Manager and the server's address for the
   provider. From then on it is an ordinary OpenAI-compatible provider: the same guard, retries, context budget,
   approvals and audit trail apply, and tools are offered to it as to any other model.

A download can be **cancelled** and **resumed**: the partial file is kept and its prefix is re-hashed before the rest is
requested. A wrong or oversized download is deleted. Free disk space is checked before a download starts.

## Unsloth Studio, and why this is not Studio

Studio is a Python application (Python 3.11–3.13, Git), needs an interactive first-run password and API keys created
in its UI, and its UI is AGPL-3.0. None of that can be pinned and verified the way this app's other optional runtimes
are. The models and the engine are the same, so the app installs those directly. If you already run Studio (or any
other OpenAI-compatible server), use **Use Unsloth Studio or another server instead** in its provider row: set the endpoint
(Studio listens on `http://127.0.0.1:8888/v1`), enter its API key, then choose **Save** and pick a model.

## Behaviour worth knowing

- **Memory.** The model is held in memory while the server runs. **Stop** frees it. The server starts again at launch
  only if you left it running; Stop turns that off.
- **Graphics card.** The Vulkan build of llama.cpp uses NVIDIA, AMD and Intel GPUs and contains the CPU backends too, so
  one pinned build serves every PC. Turn **Use the graphics card** off to run on the processor only if a driver
  misbehaves. The card restarts the server to apply it.
- **Context and memory.** Each model runs with the window pinned for it (65,536 tokens) and an 8-bit cache, and the app
  plans against that number. The window is large on purpose: Prime's own instructions and tool descriptions are about 10,000 tokens, and
  its admission check counts serialized bytes as tokens, so a window under about 40,000 refuses every run before the
  model is asked. The window costs memory on top of the model (measured with the 65,536-token window: about 2.5 GB for Qwen3.5 2B, 8 GB for Qwen3 4B Instruct and 7 GB for Qwen3.5 9B).
- **Integrity.** The program is re-checked in full before every start. A model is re-checked in full whenever its file
  size or modification time differs from when it last passed (reading 2.5 GB at every start would delay it for
  nothing). **Repair** downloads whatever no longer matches.
- **Logs.** The server's output goes to `local-ai/server.log` in the profile folder, replaced at each start; the last
  lines are shown if it stops right after starting.
- **Embeddings** are not offered for this provider (the server runs a chat model).
- **Reset.** Deleting saved credentials in a data reset stops the server and removes its key file but keeps the
  downloaded models; **Remove** deletes everything, including the models.
- **Windows x64 only.** Elsewhere the card is hidden.

## Updating the pins

Pick a llama.cpp release and a model revision, download them, and regenerate `local-ai.lock.json` with the archive's
and each file's SHA-256. Update the digests written in `src-tauri/src/localai/tests.rs` on purpose: the test is there so
a pin can only change deliberately.

## Verification

`cargo test --lib localai::tests::live -- --ignored --nocapture` downloads the real runtime and the smallest model,
starts the server, and checks that the key is accepted and a wrong one refused, that the machine's network address does
not answer, that the key is in a file rather than on the command line, and that stop, start, CPU-only restart and
remove work.

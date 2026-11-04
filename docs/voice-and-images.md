# Voice and images

Configure the separate OpenAI key in **Settings → Providers → Capability services**. Chat-provider keys do not enable these features. The media key is sent only to OpenAI's official API, even when chat uses Anthropic, OpenRouter or a local endpoint. Missing setup disables the relevant media actions with guidance; ordinary chat remains available.

## Dictation and voice

Open **Voice and dictation** in either window's composer. Choose the system microphone or refresh the device list, then start dictation or a voice conversation. Microphone access must be enabled in Windows Privacy settings. A visible state indicates recording, transcription, agent reasoning or spoken playback. Only one native audio session can own the devices, and both windows can observe and control it.

Use **Finish utterance** to send a completed recording to `gpt-transcribe`. Dictation stores its text locally; **Use dictation in composer** inserts it only when requested. Saved dictations can be restored from the same dialog. Voice conversations send that text through the selected Rig agent, including its current instructions, approved memories, reasoning settings, preset tool allowlist and normal action approvals. Its canonical user and assistant turns are saved in the chat. OpenAI Realtime (`gpt-realtime-2.1-mini`) speaks the selected agent's answer and never owns chat reasoning or tools. **Read latest answer aloud** uses that same backend WebSocket workflow, without a microphone.

**Mute microphone** excludes new input. **Interrupt voice** cancels the current agent/speech turn, clears queued speech and returns conversational voice to recording. **Stop voice** ends the session and discards unfinished input. The default **Stop voice when its window is hidden or closed** releases capture and playback on hiding; clear it explicitly to continue while hidden. Temporary-chat close, application exit and profile replacement always stop and drain owned work before cleanup.

Raw microphone recordings are discarded by default. Enable **Save raw microphone recordings** before starting to retain completed WAV recordings explicitly. They remain owned by that chat and can be downloaded through the existing attachment controls. Temporary transcripts, jobs and explicitly retained audio stay in the temporary store and disappear on close. Neither microphone blobs nor generated speech are serialized as giant text in selected-agent context; explicitly saved recordings use their saved transcript observation.

Native audio uses bounded mono 24 kHz PCM: completed utterances are limited to two minutes, queued speech to one minute and service WAV uploads to 25 MiB. Narration is limited to 20000 UTF-8 bytes and three minutes per response. Playback completion is tracked separately from generation completion. Interruption truncates at consumed audio after subtracting pending native-device latency. These limits can produce actionable errors for long input or output; start a shorter utterance or read a shorter answer.

## Images

Open **Images**, enter a prompt, choose size and quality, and optionally add up to four owned PNG, JPEG or WebP references. **Generate image** and **Edit image** work even when the selected chat model does not call tools. The selected agent can also call `generate_image` or `edit_image`; each call uses the existing approval dialog before sending its prompt/references to OpenAI or incurring API charges. Presets can disable either tool. Both routes use `gpt-image-2.5-sunburst` and the same bounded image transport and owner-checked immutable storage.

Sizes are auto, 1024×1024, 1536×1024 and 1024×1536. Quality is auto, low, medium, high, xhigh or max. Prompts are limited to 16000 UTF-8 bytes and each reference/result to 32 MiB. A new generation starts an artifact; editing an existing gallery version appends the next version without replacing earlier images. Refresh the gallery, choose an earlier version as a reference, or **Save file** to download. Forked chats receive independent owned asset references, and gallery reads never authorize another chat's assets.

Standalone progress, cancellation and retry-save controls appear in **Capability operations**. Agent image tools use the current run's ordinary cancellation, approval and persistence controls. Paid transcription, Realtime and image operations never retry automatically after uncertain delivery; retry explicitly if appropriate. No media is uploaded automatically, and no key or remote error body appears in job results.

Automated qualification uses owned synthetic audio/device adapters and local HTTP/WebSocket fixtures. It does not establish physical microphone/speaker compatibility, installed-app permissions, live-model/account access or signed-install acceptance.

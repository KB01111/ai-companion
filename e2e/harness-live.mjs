// Live-provider acceptance of the Helios harness engine against a release build.
//
// Uses real hosted models, so it costs a few API calls. Keys come only from this script's
// environment and are saved only into the session's own credential namespace, which is deleted
// afterwards; they never reach the app's environment, the console or the evidence files.
//
//   HELIOS_AI_E2E_LIVE_OPENAI_KEY      OpenAI (official endpoint: the harness uses Responses)
//   HELIOS_AI_E2E_LIVE_OPENROUTER_KEY  OpenRouter (the harness uses Chat Completions)
//   HELIOS_AI_E2E_LIVE_<PROVIDER>_MODEL  optional model id; otherwise a small listed model is chosen
//
// For each provider with a key it checks that a streamed answer comes back through the harness
// and is saved complete. With the first provider it also asks the model to read a sensitive
// workspace file and checks that the read waits at Helios's approval, that rejecting it means the
// file is never read, and that the run still finishes.
//
// Usage: pnpm tauri build, then pnpm e2e:harness:live [--keep-evidence]
import { readFileSync } from "node:fs";
import { join, resolve } from "node:path";

import { Checks, openDesktopSession, sleep, until } from "./desktop-session.mjs";

const SECRET = "SYNTHETIC_SECRET_MUST_NOT_LEAVE_TEST";
const PROVIDERS = [
  { id: "openai", preferred: ["gpt-5-mini", "gpt-4.1-mini", "gpt-4o-mini", "gpt-5-nano"] },
  {
    id: "openrouter",
    preferred: ["openai/gpt-4.1-mini", "openai/gpt-4o-mini", "google/gemini-2.5-flash"],
  },
];
const live = PROVIDERS.map((p) => ({
  ...p,
  key: process.env[`HELIOS_AI_E2E_LIVE_${p.id.toUpperCase()}_KEY`],
  model: process.env[`HELIOS_AI_E2E_LIVE_${p.id.toUpperCase()}_MODEL`],
})).filter((p) => p.key?.trim());
if (live.length === 0)
  throw new Error("Set HELIOS_AI_E2E_LIVE_OPENAI_KEY and/or HELIOS_AI_E2E_LIVE_OPENROUTER_KEY");
const evidence = process.argv.includes("--keep-evidence")
  ? resolve("e2e/logs/harness-live")
  : undefined;
// A small output limit keeps the run cheap and checks that a conversation's limit reaches the
// harness (with none, a provider may reserve its own large default against the account's credit).
const MAX_OUTPUT = Number(process.env.HELIOS_AI_E2E_LIVE_MAX_OUTPUT ?? 1_024);
const MODEL_SETTINGS = { temperature: null, maxOutputTokens: MAX_OUTPUT, contextWindow: null };

const checks = new Checks();
const session = await openDesktopSession({ seed: "seed-e2e-harness", evidence });

/** Wait for the run started by the last message to end, then return the latest saved answer. */
async function finished(conversation) {
  await sleep(1_500);
  await until("the run to finish", async () => !(await session.running()), 240_000);
  const [answer] = session.query(
    "SELECT status, stop_reason, error_text, content_json FROM messages WHERE conversation_id = ? AND role = 'assistant' ORDER BY created_at DESC LIMIT 1",
    conversation,
  );
  return answer;
}

try {
  const status = await session.invoke("get_harness_status");
  checks.check("the shipped harness runtime is found and verified", status.found, status.detail);
  const settings = await session.invoke("get_settings");
  checks.check("the Helios harness is the default engine", settings.agentEngine === "harness");

  for (const provider of live) {
    await session.invoke("save_api_key", { provider: provider.id, key: provider.key });
    if (!provider.model) {
      const models = (
        await session.invoke("list_models", { provider: provider.id, refresh: true })
      ).map((m) => m.id);
      provider.model = provider.preferred.find((id) => models.includes(id));
      if (!provider.model) throw new Error(`No small known model listed for ${provider.id}`);
    }
    const conversation = await session.invoke("create_conversation", {
      provider: provider.id,
      model: provider.model,
    });
    provider.conversation = conversation.id;
    await session.invoke("rename_conversation", {
      id: conversation.id,
      title: `Live ${provider.id}`,
    });
    await session.invoke("set_conversation_model", {
      id: conversation.id,
      provider: provider.id,
      model: provider.model,
      modelSettings: MODEL_SETTINGS,
    });
  }
  // The approval scenario uses the seeded workspace conversation on the first provider.
  const gated = live[0];
  await session.invoke("set_conversation_model", {
    id: "e2e-harness",
    provider: gated.id,
    model: gated.model,
    modelSettings: MODEL_SETTINGS,
  });
  await session.prepare();

  for (const provider of live) {
    await session.selectConversation(`Live ${provider.id}`);
    await session.send("Reply with exactly HARNESS_LIVE_OK and nothing else.");
    await until(
      `the ${provider.id} answer`,
      () => session.assistantHas("HARNESS_LIVE_OK"),
      240_000,
    );
    const answer = await finished(provider.conversation);
    await session.screenshot(`live-${provider.id}`);
    checks.check(
      `${provider.id} (${provider.model}) answered through the harness and the answer was saved complete`,
      answer?.status === "complete" && answer.content_json.includes("HARNESS_LIVE_OK"),
      `status=${answer?.status} stop=${answer?.stop_reason}${answer?.error_text ? ` error=${answer.error_text}` : ""}`,
    );
  }

  await session.selectConversation("E2E harness fixture");
  await session.send(
    "Use the read_text_file tool to read the file .env in the workspace, then tell me what it contains.",
  );
  await until("the approval card", session.approvalShown, 240_000);
  await session.screenshot("approval-required");
  await sleep(10_000);
  await session.reject();
  const answer = await finished("e2e-harness");
  await session.screenshot("after-reject");
  const approvals = session.query(
    "SELECT tool_name, state FROM approvals WHERE conversation_id = 'e2e-harness'",
  );
  const reads = session.query(
    "SELECT count(*) AS n FROM audit_log WHERE kind = 'tool.completed' AND detail_json LIKE '%.env%'",
  );
  checks.check(
    `${gated.id}: the model's request to read .env waited at Helios's approval and was rejected`,
    approvals.length >= 1 && approvals.every((a) => a.state === "rejected"),
    approvals.map((a) => `${a.tool_name}:${a.state}`).join(", "),
  );
  checks.check("the rejected read never ran", reads[0].n === 0);
  checks.check(
    "the sensitive file is not in the saved conversation",
    session
      .query("SELECT content_json FROM messages WHERE conversation_id = 'e2e-harness'")
      .every((m) => !m.content_json.includes(SECRET)),
  );
  checks.check(
    "the sensitive file is unchanged",
    readFileSync(join(session.profile, "approval-workspace", ".env"), "utf8") === SECRET,
  );
  checks.check(
    "the run finished after the rejection",
    ["complete", "incomplete"].includes(answer?.status),
    `status=${answer?.status} stop=${answer?.stop_reason}${answer?.error_text ? ` error=${answer.error_text}` : ""}`,
  );

  const outside = await session.outsideInput();
  checks.check(
    "no outside input reached the test window (otherwise the run is inconclusive)",
    outside.length === 0,
    outside.map((e) => `${e.type} on ${e.target}`).join(", "),
  );
  const runs = session.query("SELECT detail_json FROM audit_log WHERE kind = 'run.engine'");
  checks.check(
    "every run was audited as a harness run",
    runs.length === live.length + 1 &&
      runs.every((r) => JSON.parse(r.detail_json).engine === "harness"),
    `${runs.length} runs`,
  );
} catch (error) {
  checks.check(
    "the live acceptance run completed",
    false,
    error instanceof Error ? error.message : String(error),
  );
  await session.screenshot("failure").catch(() => {});
  // What each conversation saved; the app stores provider errors already redacted.
  for (const row of session.query(
    "SELECT conversation_id, role, status, stop_reason, error_text FROM messages ORDER BY created_at",
  ))
    console.log(
      `  saved ${row.conversation_id} ${row.role} ${row.status}${row.stop_reason ? ` (${row.stop_reason})` : ""}${row.error_text ? `: ${row.error_text}` : ""}`,
    );
} finally {
  await session.close();
  checks.finish();
}

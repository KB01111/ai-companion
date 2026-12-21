/**
 * Typed facade over the generated tauri-specta bindings.
 *
 * Generated commands return `{ status, data | error }`; the app prefers exceptions, so every
 * result goes through `unwrap`, which throws a `CommandFailure` carrying the backend's error code.
 * All native calls go through this module, which keeps the rest of the UI free of IPC details and
 * gives tests a single seam to mock.
 */
import { commands, type CommandError, type ErrorCode, type AgentEvent } from "@/bindings";
import { Channel } from "@tauri-apps/api/core";

/** Whether the page is running inside the desktop app (Tauri injects its IPC bridge). */
export function hasNativeBackend(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

class CommandFailure extends Error {
  readonly code: ErrorCode | "unknown";

  constructor(error: CommandError | { code: "unknown"; message: string }) {
    super(error.message);
    this.name = "CommandFailure";
    this.code = error.code;
  }
}

type Result<T> = { status: "ok"; data: T } | { status: "error"; error: CommandError };

async function unwrap<T>(pending: Promise<Result<T>>): Promise<T> {
  let result: Result<T>;
  try {
    result = await pending;
  } catch (e) {
    // A rejection that is not a command error: the IPC layer itself failed (denied, not running).
    throw new CommandFailure({
      code: "unknown",
      message: e instanceof Error ? e.message : String(e),
    });
  }
  if (result.status === "error") throw new CommandFailure(result.error);
  return result.data;
}

export const api = {
  getUpdateAuth: () => unwrap(commands.getUpdateAuth()),
  signInForUpdates: () => unwrap(commands.signInForUpdates()),
  signOutForUpdates: () => unwrap(commands.signOutForUpdates()),
  automationState: (conversationId: string) => unwrap(commands.automationState(conversationId)),
  automationWindows: (conversationId: string) => unwrap(commands.automationWindows(conversationId)),
  automationControl: (
    conversationId: string,
    action: Parameters<typeof commands.automationControl>[1],
  ) => unwrap(commands.automationControl(conversationId, action)),
  automationPreview: (
    conversationId: string,
    action: Parameters<typeof commands.automationPreview>[1],
  ) => unwrap(commands.automationPreview(conversationId, action)),
  computerDrivers: () => unwrap(commands.computerDrivers()),
  computerDriverAction: (action: Parameters<typeof commands.computerDriverAction>[0]) =>
    unwrap(commands.computerDriverAction(action)),
  knowledgeState: () => unwrap(commands.knowledgeState()),
  knowledgeConfigure: (setup: Parameters<typeof commands.knowledgeConfigure>[0]) =>
    unwrap(commands.knowledgeConfigure(setup)),
  knowledgeAddNote: (title: string, text: string) => unwrap(commands.knowledgeAddNote(title, text)),
  knowledgeAddFile: () => unwrap(commands.knowledgeAddFile()),
  knowledgeRemove: (id: string) => unwrap(commands.knowledgeRemove(id)),
  knowledgeSearch: (query: string) => unwrap(commands.knowledgeSearch(query)),
  integrationState: () => unwrap(commands.integrationState()),
  integrationAction: (action: Parameters<typeof commands.integrationAction>[0]) =>
    unwrap(commands.integrationAction(action)),
  pluginState: () => unwrap(commands.pluginState()),
  pluginPreview: (request: Parameters<typeof commands.pluginPreview>[0]) =>
    unwrap(commands.pluginPreview(request)),
  pluginAction: (action: Parameters<typeof commands.pluginAction>[0]) =>
    unwrap(commands.pluginAction(action)),
  scheduleState: () => unwrap(commands.scheduleState()),
  scheduleAction: (action: Parameters<typeof commands.scheduleAction>[0]) =>
    unwrap(commands.scheduleAction(action)),
  analysisRuntimeStatus: () => unwrap(commands.analysisRuntimeStatus()),
  installAnalysisRuntime: () => unwrap(commands.installAnalysisRuntime()),
  analysisAction: (
    conversationId: string,
    request: Parameters<typeof commands.analysisAction>[1],
  ) => unwrap(commands.analysisAction(conversationId, request)),
  artifactPage: (conversationId: string, after: string | null, images: boolean) =>
    unwrap(commands.artifactPage(conversationId, after, images)),
  artifactVersions: (conversationId: string, id: string, before: number | null) =>
    unwrap(commands.artifactVersions(conversationId, id, before)),
  reviseArtifact: (
    conversationId: string,
    id: string,
    baseVersion: number,
    revision: Parameters<typeof commands.reviseArtifact>[3],
  ) => unwrap(commands.reviseArtifact(conversationId, id, baseVersion, revision)),
  imageAction: (conversationId: string, request: Parameters<typeof commands.imageAction>[1]) =>
    unwrap(commands.imageAction(conversationId, request)),
  listAudioDevices: () => unwrap(commands.listAudioDevices()),
  listVoiceSessions: () => commands.listVoiceSessions(),
  voiceControl: (id: string, action: Parameters<typeof commands.voiceControl>[1]) =>
    unwrap(commands.voiceControl(id, action)),
  startVoice: (
    conversationId: string,
    options: Parameters<typeof commands.startVoice>[1],
    onEvent: (event: AgentEvent) => void,
  ) => {
    const channel = new Channel<AgentEvent>();
    channel.onmessage = onEvent;
    return unwrap(commands.startVoice(conversationId, options, channel));
  },
  getContext: (id: string) => unwrap(commands.getContext(id)),
  getCodingWorkspaceState: (id: string) => unwrap(commands.getCodingWorkspaceState(id)),
  prepareCodingWorkspace: (
    id: string,
    replacement?: { workspaceId: string; expectedRevision: number },
  ) => unwrap(commands.prepareCodingWorkspace(id, replacement ?? null)),
  previewCodingPatch: (id: string, workspaceId: string) =>
    unwrap(commands.previewCodingPatch(id, workspaceId)),
  applyCodingPatch: (
    id: string,
    workspaceId: string,
    expectedRevision: number,
    reviewHash: string,
  ) => unwrap(commands.applyCodingPatch(id, workspaceId, expectedRevision, reviewHash)),
  previewMemoryTransfer: (
    id: string,
    kind: Parameters<typeof commands.previewMemoryTransfer>[1],
    enabled: boolean,
  ) => unwrap(commands.previewMemoryTransfer(id, kind, enabled)),
  editContext: (id: string, action: Parameters<typeof commands.editContext>[1]) =>
    unwrap(commands.editContext(id, action)),
  createTemporaryChat: () => unwrap(commands.createTemporaryChat()),
  closeTemporaryChats: () => unwrap(commands.closeTemporaryChats()),
  researchAction: (conversationId: string, input: string, extract: boolean) =>
    unwrap(commands.researchAction(conversationId, input, extract)),
  describeAttachment: (conversationId: string, id: string) =>
    unwrap(commands.describeAttachment(conversationId, id)),
  captureScreenshot: (conversationId: string, monitor: number | null = null) =>
    unwrap(commands.captureScreenshot(conversationId, monitor)),
  getCapabilityProfile: () => unwrap(commands.getCapabilityProfile()),
  testCapabilityService: (
    service: Parameters<typeof commands.testCapabilityService>[0],
    key: string | null,
  ) => unwrap(commands.testCapabilityService(service, key)),
  saveCapabilityService: (
    service: Parameters<typeof commands.saveCapabilityService>[0],
    key: string | null,
    visionModel: string | null,
  ) => unwrap(commands.saveCapabilityService(service, key, visionModel)),
  removeCapabilityKey: (service: Parameters<typeof commands.removeCapabilityKey>[0]) =>
    unwrap(commands.removeCapabilityKey(service)),
  listCapabilityJobs: () => unwrap(commands.listCapabilityJobs()),
  cancelCapabilityJob: (id: string) => unwrap(commands.cancelCapabilityJob(id)),
  resolveCapabilitySave: (id: string, discard: boolean) =>
    unwrap(commands.resolveCapabilitySave(id, discard)),
  importAssetBytes: (conversationId: string, filename: string, bytes: number[]) =>
    unwrap(commands.importAssetBytes(conversationId, filename, bytes)),
  pickAsset: (conversationId: string) => unwrap(commands.pickAsset(conversationId)),
  readAsset: (conversationId: string, id: string, offset: number) =>
    unwrap(commands.readAsset(conversationId, id, offset)),
  readAssetPreview: (conversationId: string, id: string) =>
    unwrap(commands.readAssetPreview(conversationId, id)),
  readAssetContext: (conversationId: string, id: string) =>
    unwrap(commands.readAssetContext(conversationId, id)),
  transcribeAttachment: (conversationId: string, id: string) =>
    unwrap(commands.transcribeAttachment(conversationId, id)),
  exportAsset: (conversationId: string, id: string) =>
    unwrap(commands.exportAsset(conversationId, id)),
  appReady: () => commands.appReady(),
  setNavigationReady: (ready: boolean) => commands.setNavigationReady(ready),
  getAppInfo: () => unwrap(commands.getAppInfo()),
  getSettings: () => commands.getSettings(),
  getSandboxStatus: () => commands.getSandboxStatus(),
  getPiStatus: () => commands.getPiStatus(),
  getHarnessStatus: () => commands.getHarnessStatus(),
  checkHarnessUpdate: () => unwrap(commands.checkHarnessUpdate()),
  installHarnessRuntime: (force: boolean) => unwrap(commands.installHarnessRuntime(force)),
  getHarnessInstallState: () => commands.getHarnessInstallState(),
  cancelHarnessInstall: () => commands.cancelHarnessInstall(),
  updateSettings: (patch: Parameters<typeof commands.updateSettings>[0]) =>
    unwrap(commands.updateSettings(patch)),
  setShortcut: (accelerator: string) => unwrap(commands.setShortcut(accelerator)),
  setPresentation: (mode: Parameters<typeof commands.setPresentation>[0]) =>
    unwrap(commands.setPresentation(mode)),
  showCompanion: () => commands.showCompanion(),
  hideCompanion: () => commands.hideCompanion(null),
  hidePill: () => commands.hideCompanion(true),
  fitCompanion: (height: number | null) => commands.fitCompanion(height),
  showMain: (navigation: Parameters<typeof commands.showMain>[0] = null) =>
    unwrap(commands.showMain(navigation)),
  controlMain: (action: Parameters<typeof commands.controlMain>[0]) =>
    unwrap(commands.controlMain(action)),
  setOverlayOpen: (open: boolean) => commands.setOverlayOpen(open),
  openExternal: (url: string) => unwrap(commands.openExternal(url)),
  quitApp: () => commands.quitApp(),
  checkForUpdates: (install = false) => unwrap(commands.checkForUpdates(install)),
  checkGithubUpdate: () => unwrap(commands.checkGithubUpdate()),
  installGithubUpdate: (releaseIdentity: string) =>
    unwrap(commands.installGithubUpdate(releaseIdentity)),

  listProviders: () => unwrap(commands.listProviders()),
  saveApiKey: (provider: Parameters<typeof commands.saveApiKey>[0], key: string) =>
    unwrap(commands.saveApiKey(provider, key)),
  removeApiKey: (provider: Parameters<typeof commands.removeApiKey>[0]) =>
    unwrap(commands.removeApiKey(provider)),
  testProvider: (provider: Parameters<typeof commands.testProvider>[0], key: string | null) =>
    unwrap(commands.testProvider(provider, key)),
  listModels: (provider: Parameters<typeof commands.listModels>[0], refresh = false) =>
    unwrap(commands.listModels(provider, refresh)),
  accountProxyStatus: () => unwrap(commands.accountProxyStatus()),
  accountProxyAction: (action: Parameters<typeof commands.accountProxyAction>[0]) =>
    unwrap(commands.accountProxyAction(action)),
  localAiStatus: () => unwrap(commands.localAiStatus()),
  localAiAction: (action: Parameters<typeof commands.localAiAction>[0]) =>
    unwrap(commands.localAiAction(action)),
  localAiCancel: () => unwrap(commands.localAiCancel()),
  setProviderEndpoint: (
    provider: Parameters<typeof commands.setProviderEndpoint>[0],
    endpoint: string | null,
  ) => unwrap(commands.setProviderEndpoint(provider, endpoint)),

  listConversations: (query: string | null = null) => unwrap(commands.listConversations(query)),
  conversationPage: (query: string | null = null, after: string | null = null) =>
    unwrap(commands.conversationPage(query, after)),
  archivedConversationPage: (after: string | null = null) =>
    unwrap(commands.archivedConversationPage(after)),
  setConversationArchived: (id: string, archived: boolean) =>
    unwrap(commands.setConversationArchived(id, archived)),
  setConversationPinned: (id: string, pinned: boolean) =>
    unwrap(commands.setConversationPinned(id, pinned)),
  selectBranch: (id: string, headId: string) => unwrap(commands.selectBranch(id, headId)),
  forkConversation: (id: string, headId: string) => unwrap(commands.forkConversation(id, headId)),
  loadBranchPage: (
    id: string,
    headId: string | null = null,
    before: string | null = null,
    limit: number | null = null,
  ) => unwrap(commands.loadBranchPage(id, headId, before, limit)),
  getConversation: (id: string) => unwrap(commands.getConversation(id)),
  exportConversation: (id: string) => unwrap(commands.exportConversation(id)),
  backupData: () => unwrap(commands.backupData()),
  restoreData: () => unwrap(commands.restoreData()),
  resetData: (deleteCredentials: boolean) => unwrap(commands.resetData(deleteCredentials)),
  exportDiagnostics: () => unwrap(commands.exportDiagnostics()),
  createConversation: (
    provider: Parameters<typeof commands.createConversation>[0] = null,
    model: string | null = null,
  ) => unwrap(commands.createConversation(provider, model)),
  renameConversation: (id: string, title: string) => unwrap(commands.renameConversation(id, title)),
  selectProfileConversation: (
    profile: Parameters<typeof commands.selectProfileConversation>[0],
    currentConversation: string | null = null,
  ) => unwrap(commands.selectProfileConversation(profile, currentConversation)),
  deleteConversation: (id: string) => unwrap(commands.deleteConversation(id)),
  setConversationModel: (
    id: string,
    provider: Parameters<typeof commands.setConversationModel>[1],
    model: string,
    settings: Parameters<typeof commands.setConversationModel>[3],
  ) => unwrap(commands.setConversationModel(id, provider, model, settings)),
  pickWorkspace: (id: string) => unwrap(commands.pickWorkspace(id)),
  clearWorkspace: (id: string) => unwrap(commands.clearWorkspace(id)),
  listTools: () => commands.listTools(),

  startRun: (
    request: Parameters<typeof commands.startRun>[0],
    onEvent: Parameters<typeof commands.startRun>[1],
  ) => unwrap(commands.startRun(request, onEvent)),
  cancelRun: (runId: string) => unwrap(commands.cancelRun(runId)),
  activeRunSnapshot: (conversationId: string) => unwrap(commands.activeRunSnapshot(conversationId)),
  listUnsavedRuns: () => commands.listUnsavedRuns(),
  retryRunSave: (runId: string) => unwrap(commands.retryRunSave(runId)),
  discardRunResult: (runId: string) => unwrap(commands.discardRunResult(runId)),
  resolveApproval: (
    approvalId: string,
    toolCallId: string,
    paramsHash: string,
    decision: Parameters<typeof commands.resolveApproval>[3],
  ) => unwrap(commands.resolveApproval(approvalId, toolCallId, paramsHash, decision)),
  submitFrontendToolResult: (
    runId: string,
    toolCallId: string,
    outcome: Parameters<typeof commands.submitFrontendToolResult>[2],
  ) => unwrap(commands.submitFrontendToolResult(runId, toolCallId, outcome)),
};

export function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

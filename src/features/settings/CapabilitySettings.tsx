import { useEffect, useState } from "react";
import type { CapabilityProfile, CapabilityService } from "@/bindings";
import { Button } from "@/components/ui/button";
import { api, errorMessage } from "@/lib/tauri";
import { useStore } from "@/lib/store";
import { providerMetadataRevision } from "@/features/settings/providers-store";
import { useCapabilityJobs } from "@/runtime/capability-jobs";

function ServiceSetup({
  service,
  profile,
  refresh,
}: {
  service: CapabilityService;
  profile: CapabilityProfile;
  refresh: () => Promise<void>;
}) {
  const [key, setKey] = useState("");
  const [jobId, setJobId] = useState<string>();
  // Clean forms derive from shared state; edits keep the base they were made against.
  const [visionEdit, setVisionEdit] = useState<{ base: string; value: string } | null>(null);
  const savedVision = profile.visionModel ?? "";
  const vision = visionEdit?.value ?? savedVision;
  const visionConflict = visionEdit !== null && visionEdit.base !== savedVision;
  const [working, setBusy] = useState(false);
  const [message, setMessage] = useState("");
  const { jobs } = useCapabilityJobs();
  const job = jobs.find((j) => j.id === jobId);
  const busy = working || !!(jobId && (!job || job.status === "running"));
  const tested = job?.status === "completed" && job.result?.type === "connection";
  const models = job?.result?.type === "connection" ? job.result.models : [];
  const status =
    message ||
    job?.error ||
    (tested
      ? "Connection verified. Choose a vision model if needed, then save."
      : job?.status === "cancelled"
        ? "Connection test cancelled."
        : "");
  const saved = service === "openai" ? profile.openaiKeySet : profile.tavilyKeySet;
  const label = service === "openai" ? "OpenAI capabilities" : "Tavily search and extract";
  async function test() {
    setBusy(true);
    setJobId(undefined);
    setMessage("");
    try {
      setJobId(await api.testCapabilityService(service, key || null));
    } catch (e) {
      setMessage(errorMessage(e));
    } finally {
      setBusy(false);
    }
  }
  async function save() {
    setBusy(true);
    try {
      await api.saveCapabilityService(
        service,
        key || null,
        service === "openai" ? vision || null : null,
      );
      setKey("");
      setJobId(undefined);
      await refresh();
      setVisionEdit(null);
      setMessage("Capability service saved in Credential Manager.");
    } catch (e) {
      setMessage(errorMessage(e));
    } finally {
      setBusy(false);
    }
  }
  return (
    <fieldset className="space-y-3 rounded-lg border border-border p-4" disabled={busy}>
      <legend className="px-1 font-medium">{label}</legend>
      <p className="text-xs text-muted-foreground">
        {saved ? "A separate service key is saved." : "Add a service key to enable these features."}{" "}
        {service === "openai" ? "Used only with api.openai.com." : "Used only with api.tavily.com."}
      </p>
      <label className="block text-sm">
        {label} API key
        <input
          type="password"
          autoComplete="off"
          value={key}
          placeholder={saved ? "Use saved key or enter replacement" : "Service API key"}
          onChange={(e) => {
            setKey(e.target.value);
            setJobId(undefined);
            setMessage("");
          }}
          className="mt-1 w-full rounded-md border bg-background px-3 py-2"
        />
      </label>
      {service === "openai" && (
        <>
          <label className="block text-sm">
            Vision model
            <select
              aria-label="Vision model"
              value={vision}
              onChange={(e) => {
                setVisionEdit(
                  e.target.value === savedVision
                    ? null
                    : { base: savedVision, value: e.target.value },
                );
              }}
              className="mt-1 w-full rounded-md border bg-background px-3 py-2"
            >
              <option value="">Choose after testing the connection</option>
              {Array.from(
                new Set([
                  ...models,
                  ...(profile.visionModel ? [profile.visionModel] : []),
                  ...(vision ? [vision] : []),
                ]),
              ).map((m) => (
                <option key={m} value={m}>
                  {m}
                </option>
              ))}
            </select>
          </label>
          {visionConflict && (
            <p role="alert" className="text-xs">
              The saved vision model changed in another window. Choose a model again before saving.
            </p>
          )}
          <p className="text-xs text-muted-foreground">
            Transcription: {profile.transcriptionModel}. Live speech: {profile.realtimeModel}.
            Images: {profile.imageModel}. Vision stays disabled until you select a model.
          </p>
        </>
      )}
      <div className="flex flex-wrap gap-2">
        <Button size="sm" variant="outline" disabled={!key && !saved} onClick={() => void test()}>
          Test connection
        </Button>
        <Button size="sm" disabled={!tested || visionConflict} onClick={() => void save()}>
          Save service
        </Button>
        {saved && (
          <Button
            size="sm"
            variant="ghost"
            onClick={() => {
              setBusy(true);
              setJobId(undefined);
              setMessage("");
              void api
                .removeCapabilityKey(service)
                .then(refresh)
                .catch((e) => setMessage(errorMessage(e)))
                .finally(() => setBusy(false));
            }}
          >
            Remove service key
          </Button>
        )}
      </div>
      {status && (
        <p role="status" className="text-xs">
          {status}
        </p>
      )}
      {busy && (
        <p role="status" className="text-xs">
          Checking service… Use Cancel operation below to stop a connection test.
        </p>
      )}
    </fieldset>
  );
}

export function CapabilitySettings() {
  const [profile, setProfile] = useState<CapabilityProfile>();
  const [error, setError] = useState<string>();
  const providerRevision = useStore(providerMetadataRevision);
  const refresh = async () => {
    setProfile(await api.getCapabilityProfile());
    setError(undefined);
  };
  useEffect(() => {
    let alive = true;
    void api
      .getCapabilityProfile()
      .then((p) => {
        if (!alive) return;
        setProfile(p);
        setError(undefined);
      })
      .catch((e) => {
        if (alive) setError(errorMessage(e));
      });
    return () => {
      alive = false;
    };
  }, [providerRevision]);
  return (
    <section aria-label="Capability services" className="mt-6 space-y-4 border-t pt-5">
      <h3 className="font-medium">Capability services</h3>
      <p className="text-sm text-muted-foreground">
        These service keys are separate from your chat provider. Files leave this device only when
        you request a capability.
      </p>
      {error && <p role="alert">{error}</p>}
      {profile && (
        <>
          {(["openai", "tavily"] as const).map((service) => (
            <ServiceSetup key={service} service={service} profile={profile} refresh={refresh} />
          ))}
        </>
      )}
    </section>
  );
}

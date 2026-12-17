import { CircleNotchIcon as Loader2 } from "@phosphor-icons/react/dist/csr/CircleNotch";
import { useEffect, useRef, useState } from "react";

import type { AppInfo, UpdateAuthStatus, UpdateStatus } from "@/bindings";
import { Button } from "@/components/ui/button";
import { notify } from "@/features/notices/notice-store";
import { api, errorMessage } from "@/lib/tauri";

import { SettingsGroup } from "./SettingsGroup";
import { Field } from "./Field";
import { GithubUpdater } from "./GithubUpdater";

export function AboutSettings() {
  const [info, setInfo] = useState<AppInfo | null>(null);
  const [auth, setAuth] = useState<UpdateAuthStatus | null>(null);
  const [authError, setAuthError] = useState<string | null>(null);
  const authRequest = useRef(0);
  const [update, setUpdate] = useState<UpdateStatus | null>(null);
  const [operation, setOperation] = useState<
    "check" | "install" | "sign-in" | "sign-out" | "auth-status" | null
  >(null);
  const checking = operation !== null;
  const [confirming, setConfirming] = useState(false);

  useEffect(() => {
    let active = true;
    void api
      .getAppInfo()
      .then((value) => {
        if (active) setInfo(value);
      })
      .catch((e: unknown) => notify("error", errorMessage(e)));
    void api
      .getUpdateAuth()
      .then((value) => {
        if (active) setAuth(value);
      })
      .catch((e: unknown) => {
        if (active) setAuthError(errorMessage(e));
      });
    return () => {
      active = false;
      authRequest.current += 1;
    };
  }, []);

  async function readAuthStatus(request = authRequest.current) {
    try {
      const value = await api.getUpdateAuth();
      if (request !== authRequest.current) return null;
      setAuth(value);
      setAuthError(null);
      return value;
    } catch (error) {
      if (request !== authRequest.current) return null;
      setAuth(null);
      setAuthError(errorMessage(error));
      return null;
    }
  }

  async function retryStatus() {
    setOperation("auth-status");
    try {
      await readAuthStatus();
    } finally {
      setOperation(null);
    }
  }

  async function changeAccount(signIn: boolean) {
    const request = ++authRequest.current;
    setConfirming(false);
    setUpdate(null);
    setOperation(signIn ? "sign-in" : "sign-out");
    try {
      const result = await (signIn ? api.signInForUpdates() : api.signOutForUpdates());
      if (request !== authRequest.current) return;
      setAuth(result);
      setAuthError(null);
    } catch (error) {
      if (request !== authRequest.current) return;
      notify("error", errorMessage(error));
      await readAuthStatus(request);
    } finally {
      if (request === authRequest.current) setOperation(null);
    }
  }

  async function check(install = false) {
    if (!auth?.signedIn || checking) return;
    setConfirming(false);
    setOperation(install ? "install" : "check");
    try {
      setUpdate(await api.checkForUpdates(install));
    } catch (error) {
      notify("error", errorMessage(error));
      const currentAuth = await readAuthStatus();
      if (!currentAuth?.signedIn) setUpdate(null);
    } finally {
      setOperation(null);
    }
  }

  return (
    <div className="space-y-6 pb-4">
      <SettingsGroup title="Installation">
        <div className="space-y-1 py-3 text-sm">
          <div className="text-base font-semibold">Helios AI {info?.version}</div>
          <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-0.5 text-xs text-muted-foreground">
            <dt>WebView2</dt>
            <dd>{info?.webviewVersion ?? "unknown"}</dd>
            <dt>Data folder</dt>
            <dd className="truncate font-mono" title={info?.dataDir}>
              {info?.dataDir}
            </dd>
          </dl>
          <p className="pt-2 text-xs text-muted-foreground">
            No telemetry or analytics. Provider requests use the native backend and your own key.
            Google sign-in identifies your update account. Private update checks and downloads go
            through the Helios update service; your conversations are not uploaded.
          </p>
        </div>
      </SettingsGroup>
      <SettingsGroup title="Update service">
        <Field
          id="updates"
          label="Updates"
          hint={
            operation === "install"
              ? "Downloading and verifying the update. Helios AI will restart to install it."
              : (authError ?? update?.message ?? auth?.message ?? "Checking update sign-in status…")
          }
        >
          {authError && (
            <Button
              size="sm"
              variant="outline"
              disabled={checking}
              onClick={() => void retryStatus()}
            >
              Retry sign-in status
            </Button>
          )}
          {auth?.configured && (
            <div className="flex flex-wrap items-center gap-2">
              {auth.signedIn ? (
                <>
                  <span className="text-sm text-muted-foreground">{auth.email}</span>
                  <Button
                    size="sm"
                    variant="outline"
                    disabled={checking}
                    onClick={() => void changeAccount(false)}
                  >
                    Sign out
                  </Button>
                </>
              ) : (
                <Button size="sm" disabled={checking} onClick={() => void changeAccount(true)}>
                  {operation === "sign-in" && <Loader2 className="animate-spin" />}
                  {operation === "sign-in" ? "Signing in…" : "Sign in with Google"}
                </Button>
              )}
              {operation === "sign-in" && (
                <Button size="sm" variant="outline" onClick={() => void changeAccount(false)}>
                  Cancel sign-in
                </Button>
              )}
            </div>
          )}
          <Button
            size="sm"
            variant="outline"
            disabled={checking || !auth?.signedIn}
            onClick={() => void check(false)}
          >
            {(operation === "check" || operation === "install") && (
              <Loader2 className="animate-spin" />
            )}
            {operation === "install" ? "Installing update…" : "Check for updates"}
          </Button>
          {auth?.signedIn && update?.available && !confirming && (
            <Button size="sm" disabled={checking} onClick={() => setConfirming(true)}>
              Install update…
            </Button>
          )}
          {confirming && (
            <div
              role="alertdialog"
              aria-label="Install update"
              className="space-y-2"
              onKeyDown={(event) => {
                if (event.key === "Escape") {
                  event.stopPropagation();
                  setConfirming(false);
                }
              }}
            >
              <p className="text-sm">
                Stop or finish active work and save or discard unsaved answers first. Installation
                stops remaining work and restarts the app. A failed download can be retried.
              </p>
              <Button size="sm" disabled={checking} onClick={() => void check(true)}>
                Confirm installation and restart
              </Button>
              <Button size="sm" variant="outline" onClick={() => setConfirming(false)}>
                Cancel
              </Button>
            </div>
          )}
        </Field>
      </SettingsGroup>
      <GithubUpdater />
      <SettingsGroup title="Application">
        <Field
          id="quit"
          label="Quit Helios AI"
          hint="Closing a window keeps Helios AI running in the tray. Quitting stops it, the activation shortcut and any scheduled work."
          control={
            <Button
              id="quit"
              size="sm"
              variant="outline"
              onClick={() =>
                void Promise.resolve(api.quitApp()).catch((e: unknown) =>
                  notify("error", errorMessage(e)),
                )
              }
            >
              Quit
            </Button>
          }
        />
      </SettingsGroup>
    </div>
  );
}

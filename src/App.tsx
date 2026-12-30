import { FormEvent, useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { check, type Update } from "@tauri-apps/plugin-updater";
import { relaunch } from "@tauri-apps/plugin-process";

interface BlockerState {
  blockedDomains: string[];
  appliedDomains: string[];
  blockedApps: string[];
  appliedApps: string[];
  isBlockingEnabled: boolean;
  forceSafeSearch: boolean;
  appliedForceSafeSearch: boolean;
  isPasswordEnabled: boolean;
  isUnlocked: boolean;
  hasPendingChanges: boolean;
  autoUpdateEnabled: boolean;
  breaksPerDay: number;
  breakMinutes: number;
  breaksUsed: number;
  breaksLeft: number;
  breakActive: boolean;
  breakEndsAtMs: number | null;
}

type ActiveTab = "websites" | "apps";
type ModalMode = null | "set-password" | "unlock" | "disable-password";

export default function App() {
  const [state, setState] = useState<BlockerState>({
    blockedDomains: [],
    appliedDomains: [],
    blockedApps: [],
    appliedApps: [],
    isBlockingEnabled: true,
    forceSafeSearch: false,
    appliedForceSafeSearch: false,
    isPasswordEnabled: false,
    isUnlocked: true,
    hasPendingChanges: false,
    autoUpdateEnabled: false,
    breaksPerDay: 0,
    breakMinutes: 0,
    breaksUsed: 0,
    breaksLeft: 0,
    breakActive: false,
    breakEndsAtMs: null,
  });

  const [activeTab, setActiveTab] = useState<ActiveTab>("websites");
  const [urlInput, setUrlInput] = useState("");
  const [appInput, setAppInput] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);

  const [availableUpdate, setAvailableUpdate] = useState<Update | null>(null);
  const [checkingUpdates, setCheckingUpdates] = useState(false);
  const [installingUpdate, setInstallingUpdate] = useState(false);
  const didAutoCheckRef = useRef(false);

  const [modalMode, setModalMode] = useState<ModalMode>(null);
  const [passwordInput, setPasswordInput] = useState("");
  const [confirmInput, setConfirmInput] = useState("");
  const [modalError, setModalError] = useState<string | null>(null);

  const [breakTimesInput, setBreakTimesInput] = useState("");
  const [breakMinutesInput, setBreakMinutesInput] = useState("");
  const [, setBreakTick] = useState(0);
  const lastFetchedDateRef = useRef("");

  const canEdit = !state.isPasswordEnabled || state.isUnlocked;

  const checkForUpdates = useCallback(async (silent: boolean) => {
    setCheckingUpdates(true);
    if (!silent) {
      setError(null);
      setStatus(null);
    }
    try {
      const update = await check();
      if (update) {
        setAvailableUpdate(update);
        if (!silent) {
          setStatus(`Update v${update.version} is available.`);
        }
      } else {
        setAvailableUpdate(null);
        if (!silent) {
          setStatus("You're on the latest version.");
        }
      }
    } catch (err) {
      if (!silent) {
        setError(`Update check failed: ${String(err)}`);
      }
    } finally {
      setCheckingUpdates(false);
    }
  }, []);

  useEffect(() => {
    invoke<BlockerState>("get_state")
      .then((loaded) => {
        lastFetchedDateRef.current = new Date().toDateString();
        setState(loaded);
        if (loaded.autoUpdateEnabled && !didAutoCheckRef.current) {
          didAutoCheckRef.current = true;
          void checkForUpdates(true);
        }
      })
      .catch((err) => setError(String(err)));
  }, [checkForUpdates]);

  // The daily break quota rolls over at midnight, but the backend only
  // recomputes on request. Refetch when the local date changes (app left
  // open overnight) or the window regains focus, so the quota display
  // never goes stale.
  const refreshState = useCallback(() => {
    lastFetchedDateRef.current = new Date().toDateString();
    invoke<BlockerState>("get_state")
      .then(setState)
      .catch(() => {});
  }, []);

  useEffect(() => {
    const id = setInterval(() => {
      if (new Date().toDateString() !== lastFetchedDateRef.current) {
        refreshState();
      }
    }, 30_000);
    window.addEventListener("focus", refreshState);
    return () => {
      clearInterval(id);
      window.removeEventListener("focus", refreshState);
    };
  }, [refreshState]);

  // Keep break setting inputs in sync with the backend state.
  useEffect(() => {
    setBreakTimesInput(state.breaksPerDay > 0 ? String(state.breaksPerDay) : "");
    setBreakMinutesInput(
      state.breakMinutes > 0 ? String(state.breakMinutes) : ""
    );
  }, [state.breaksPerDay, state.breakMinutes]);

  // While a break is active, tick the countdown each second and poll the
  // backend so the UI switches over as soon as blocking is restored.
  useEffect(() => {
    if (!state.breakActive) return;
    const id = setInterval(() => {
      lastFetchedDateRef.current = new Date().toDateString();
      setBreakTick((t) => t + 1);
      invoke<BlockerState>("get_state")
        .then(setState)
        .catch(() => {});
    }, 1000);
    return () => clearInterval(id);
  }, [state.breakActive]);

  function formatBreakRemaining() {
    if (!state.breakEndsAtMs) return "0:00";
    const total = Math.max(
      0,
      Math.ceil((state.breakEndsAtMs - Date.now()) / 1000)
    );
    const minutes = Math.floor(total / 60);
    const seconds = total % 60;
    return `${minutes}:${String(seconds).padStart(2, "0")}`;
  }

  function clearFeedback() {
    setError(null);
    setStatus(null);
  }

  function closeModal() {
    setModalMode(null);
    setPasswordInput("");
    setConfirmInput("");
    setModalError(null);
  }

  async function handleAddDomain(e: FormEvent) {
    e.preventDefault();
    if (!urlInput.trim() || busy) return;
    clearFeedback();
    try {
      const next = await invoke<BlockerState>("add_domain", {
        rawInput: urlInput,
      });
      setState(next);
      setUrlInput("");
    } catch (err) {
      setError(String(err));
    }
  }

  async function handleRemoveDomain(domain: string) {
    const canRemove = canEdit || !state.appliedDomains.includes(domain);
    if (!canRemove || busy) return;
    clearFeedback();
    try {
      const next = await invoke<BlockerState>("remove_domain", { domain });
      setState(next);
    } catch (err) {
      setError(String(err));
    }
  }

  async function handleAddApp(e: FormEvent) {
    e.preventDefault();
    if (!appInput.trim() || busy) return;
    clearFeedback();
    try {
      const next = await invoke<BlockerState>("add_app", {
        rawInput: appInput,
      });
      setState(next);
      setAppInput("");
    } catch (err) {
      setError(String(err));
    }
  }

  async function handleRemoveApp(app: string) {
    const isApplied = state.appliedApps.some(
      (a) => a.toLowerCase() === app.toLowerCase()
    );
    const canRemove = canEdit || !isApplied;
    if (!canRemove || busy) return;
    clearFeedback();
    try {
      const next = await invoke<BlockerState>("remove_app", { app });
      setState(next);
    } catch (err) {
      setError(String(err));
    }
  }

  async function handleToggleBlocking(enabled: boolean) {
    if (!canEdit || busy) return;
    clearFeedback();
    try {
      const next = await invoke<BlockerState>("set_blocking_enabled", {
        enabled,
      });
      setState(next);
    } catch (err) {
      setError(String(err));
    }
  }

  async function handleToggleSafeSearch(enabled: boolean) {
    const canToggle = canEdit || enabled || !state.appliedForceSafeSearch;
    if (!canToggle || busy) return;
    clearFeedback();
    try {
      const next = await invoke<BlockerState>("set_force_safe_search", {
        enabled,
      });
      setState(next);
    } catch (err) {
      setError(String(err));
    }
  }

  async function handleApplyChanges() {
    if (busy || !state.hasPendingChanges) return;
    clearFeedback();
    setBusy(true);
    try {
      const next = await invoke<BlockerState>("apply_changes");
      setState(next);
      setStatus("Changes applied.");
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleDiscardChanges() {
    if (busy || !state.hasPendingChanges) return;
    clearFeedback();
    try {
      const next = await invoke<BlockerState>("discard_changes");
      setState(next);
      setStatus("Unsaved changes discarded.");
    } catch (err) {
      setError(String(err));
    }
  }

  async function handleToggleAutoUpdate(enabled: boolean) {
    if (!canEdit || busy) return;
    clearFeedback();
    try {
      const next = await invoke<BlockerState>("set_auto_update_enabled", {
        enabled,
      });
      setState(next);
      setStatus(
        enabled
          ? "Automatic update checks enabled."
          : "Automatic update checks disabled."
      );
      if (enabled) {
        void checkForUpdates(true);
      }
    } catch (err) {
      setError(String(err));
    }
  }

  async function handleSaveBreakSettings() {
    if (busy) return;
    clearFeedback();
    const timesPerDay = parseInt(breakTimesInput, 10) || 0;
    const minutes = parseInt(breakMinutesInput, 10) || 0;
    try {
      const next = await invoke<BlockerState>("set_break_settings", {
        timesPerDay,
        minutes,
      });
      setState(next);
      setStatus(
        timesPerDay > 0
          ? `Daily breaks set: ${timesPerDay} × ${minutes} min.`
          : "Daily breaks disabled."
      );
    } catch (err) {
      setError(String(err));
    }
  }

  async function handleStartBreak() {
    if (busy || state.breakActive || state.breaksLeft <= 0) return;
    clearFeedback();
    try {
      const next = await invoke<BlockerState>("start_break");
      setState(next);
      setStatus("Break started. Blocking is lifted until the timer ends.");
    } catch (err) {
      setError(String(err));
    }
  }

  async function handleEndBreak() {
    if (busy || !state.breakActive) return;
    clearFeedback();
    try {
      const next = await invoke<BlockerState>("end_break_early");
      setState(next);
      setStatus("Break ended. Blocking restored.");
    } catch (err) {
      setError(String(err));
    }
  }

  async function handleInstallUpdate() {
    if (!availableUpdate || installingUpdate) return;
    clearFeedback();
    setInstallingUpdate(true);
    try {
      await availableUpdate.downloadAndInstall();
      await relaunch();
    } catch (err) {
      setError(`Failed to install update: ${String(err)}`);
      setInstallingUpdate(false);
    }
  }

  async function handleTogglePassword(wantEnabled: boolean) {
    clearFeedback();
    if (wantEnabled) {
      setModalMode("set-password");
      return;
    }

    if (state.isUnlocked) {
      try {
        const next = await invoke<BlockerState>("disable_password", {
          password: null,
        });
        setState(next);
        setStatus("Password protection disabled.");
      } catch (err) {
        setError(String(err));
      }
    } else {
      setModalMode("disable-password");
    }
  }

  async function handleLock() {
    clearFeedback();
    try {
      const next = await invoke<BlockerState>("lock");
      setState(next);
      setStatus("Settings locked.");
    } catch (err) {
      setError(String(err));
    }
  }

  async function handleModalSubmit(e: FormEvent) {
    e.preventDefault();
    setModalError(null);

    if (modalMode === "set-password") {
      if (!passwordInput) {
        setModalError("Password cannot be empty.");
        return;
      }
      if (passwordInput !== confirmInput) {
        setModalError("Passwords do not match.");
        return;
      }
      try {
        const next = await invoke<BlockerState>("enable_password", {
          password: passwordInput,
        });
        setState(next);
        setStatus("Password protection enabled and settings locked.");
        closeModal();
      } catch (err) {
        setModalError(String(err));
      }
    } else if (modalMode === "unlock") {
      try {
        const next = await invoke<BlockerState>("unlock", {
          password: passwordInput,
        });
        setState(next);
        setStatus("Settings unlocked.");
        closeModal();
      } catch (err) {
        setModalError(String(err));
        setPasswordInput("");
      }
    } else if (modalMode === "disable-password") {
      try {
        const next = await invoke<BlockerState>("disable_password", {
          password: passwordInput,
        });
        setState(next);
        setStatus("Password protection disabled.");
        closeModal();
      } catch (err) {
        setModalError(String(err));
        setPasswordInput("");
      }
    }
  }

  const siteCount = state.blockedDomains.length;
  const appCount = state.blockedApps.length;
  const totalCount = siteCount + appCount;
  const activeBlocking = state.isBlockingEnabled && totalCount > 0;

  function buildSubtitle() {
    if (totalCount === 0) return "No websites or apps blocked yet";
    const parts: string[] = [];
    if (siteCount > 0) {
      parts.push(`${siteCount} ${siteCount === 1 ? "site" : "sites"}`);
    }
    if (appCount > 0) {
      parts.push(`${appCount} ${appCount === 1 ? "app" : "apps"}`);
    }
    return state.isBlockingEnabled
      ? `Blocking ${parts.join(" & ")}`
      : `Paused (${parts.join(" & ")} saved)`;
  }

  return (
    <div className="app">
      <header className="header">
        <div>
          <h1>Lockbox</h1>
          <p className="subtitle">{buildSubtitle()}</p>
        </div>

        <div className="header-actions">
          <span className={`pill ${activeBlocking ? "pill-active" : ""}`}>
            {activeBlocking ? "Active" : "Inactive"}
          </span>

          {state.isPasswordEnabled &&
            (state.isUnlocked ? (
              <button className="btn btn-secondary" onClick={handleLock}>
                Lock
              </button>
            ) : (
              <button
                className="btn btn-primary"
                onClick={() => setModalMode("unlock")}
              >
                Unlock
              </button>
            ))}
        </div>
      </header>

      {availableUpdate && (
        <div className="banner banner-update">
          <span>Lockbox v{availableUpdate.version} is available.</span>
          <button
            className="btn btn-primary"
            disabled={installingUpdate}
            onClick={handleInstallUpdate}
          >
            {installingUpdate ? "Installing..." : "Install & Restart"}
          </button>
        </div>
      )}

      {state.isPasswordEnabled && !state.isUnlocked && (
        <div className="banner banner-locked">
          Settings are locked. You can still add new sites or apps, but
          unlocking is required to remove items or change settings.
        </div>
      )}

      {state.breakActive && (
        <div className="banner banner-break">
          <span>
            {state.breakEndsAtMs && state.breakEndsAtMs - Date.now() > 0
              ? `Break active — blocking is temporarily lifted for the next ${formatBreakRemaining()}.`
              : "Break over — restoring blocking…"}
          </span>
        </div>
      )}

      {state.hasPendingChanges && (
        <div className="banner banner-pending">
          <span>You have unapplied changes.</span>
          <div className="banner-actions">
            <button
              className="btn btn-secondary"
              disabled={busy}
              onClick={handleDiscardChanges}
            >
              Discard
            </button>
            <button
              className="btn btn-primary"
              disabled={busy || state.breakActive}
              title={
                state.breakActive
                  ? "Wait for the active break to end before applying changes."
                  : undefined
              }
              onClick={handleApplyChanges}
            >
              {busy ? "Applying..." : "Apply Changes"}
            </button>
          </div>
        </div>
      )}

      <section className="card row-between">
        <div>
          <h2>Blocking Active</h2>
          <p className="hint">
            Blocks listed websites across all browsers and automatically quits
            listed apps.
          </p>
        </div>
        <label className="switch">
          <input
            type="checkbox"
            checked={state.isBlockingEnabled}
            disabled={!canEdit || busy}
            onChange={(e) => handleToggleBlocking(e.target.checked)}
          />
          <span className="slider" />
        </label>
      </section>

      <section className="card">
        <div className="tabs">
          <button
            type="button"
            className={`tab ${activeTab === "websites" ? "tab-active" : ""}`}
            onClick={() => setActiveTab("websites")}
          >
            Websites ({siteCount})
          </button>
          <button
            type="button"
            className={`tab ${activeTab === "apps" ? "tab-active" : ""}`}
            onClick={() => setActiveTab("apps")}
          >
            Apps ({appCount})
          </button>
        </div>

        {activeTab === "websites" ? (
          <>
            <form className="add-form" onSubmit={handleAddDomain}>
              <input
                type="text"
                placeholder="e.g. youtube.com or https://reddit.com"
                value={urlInput}
                disabled={busy}
                onChange={(e) => setUrlInput(e.target.value)}
              />
              <button
                type="submit"
                className="btn btn-primary"
                disabled={busy || !urlInput.trim()}
              >
                Add
              </button>
            </form>

            <div className="domain-list">
              {state.blockedDomains.length === 0 ? (
                <div className="empty-state">No blocked websites yet.</div>
              ) : (
                state.blockedDomains.map((domain) => {
                  const isPending = !state.appliedDomains.includes(domain);
                  const canRemove = canEdit || isPending;
                  return (
                    <div className="domain-row" key={domain}>
                      <div className="domain-info">
                        <span className="domain-name">{domain}</span>
                        {isPending && (
                          <span className="pill pill-pending">Pending</span>
                        )}
                      </div>
                      <button
                        className="btn-icon"
                        disabled={!canRemove || busy}
                        onClick={() => handleRemoveDomain(domain)}
                        title={
                          canRemove
                            ? `Remove ${domain}`
                            : "Unlock settings to remove blocked sites"
                        }
                      >
                        Remove
                      </button>
                    </div>
                  );
                })
              )}
            </div>
          </>
        ) : (
          <>
            <form className="add-form" onSubmit={handleAddApp}>
              <input
                type="text"
                placeholder="e.g. Telegram, Discord, Slack"
                value={appInput}
                disabled={busy}
                onChange={(e) => setAppInput(e.target.value)}
              />
              <button
                type="submit"
                className="btn btn-primary"
                disabled={busy || !appInput.trim()}
              >
                Add
              </button>
            </form>

            <div className="domain-list">
              {state.blockedApps.length === 0 ? (
                <div className="empty-state">
                  No blocked apps yet. Add an app name (like Telegram or
                  Discord) to close it automatically in the background.
                </div>
              ) : (
                state.blockedApps.map((app) => {
                  const isPending = !state.appliedApps.some(
                    (a) => a.toLowerCase() === app.toLowerCase()
                  );
                  const canRemove = canEdit || isPending;
                  return (
                    <div className="domain-row" key={app}>
                      <div className="domain-info">
                        <span className="domain-name">{app}</span>
                        {isPending && (
                          <span className="pill pill-pending">Pending</span>
                        )}
                      </div>
                      <button
                        className="btn-icon"
                        disabled={!canRemove || busy}
                        onClick={() => handleRemoveApp(app)}
                        title={
                          canRemove
                            ? `Remove ${app}`
                            : "Unlock settings to remove blocked apps"
                        }
                      >
                        Remove
                      </button>
                    </div>
                  );
                })
              )}
            </div>
          </>
        )}
      </section>

      <section className="card row-between">
        <div>
          <h2>Force Google SafeSearch</h2>
          <p className="hint">
            Locks Google SafeSearch on across all browsers and Incognito.
            Requires your password to turn off.
          </p>
        </div>
        <label className="switch">
          <input
            type="checkbox"
            checked={state.forceSafeSearch}
            disabled={
              busy ||
              (!canEdit && state.forceSafeSearch && state.appliedForceSafeSearch)
            }
            onChange={(e) => handleToggleSafeSearch(e.target.checked)}
          />
          <span className="slider" />
        </label>
      </section>

      <section className="card row-between">
        <div>
          <h2>Daily Breaks</h2>
          <p className="hint">
            {state.breaksPerDay === 0
              ? canEdit
                ? "On-demand windows that lift blocking for a few minutes. Enter how many per day and how long each lasts, then Save."
                : "Not set up yet. Unlock settings to configure your daily break windows."
              : canEdit
                ? "On-demand windows that lift blocking for a few minutes. Starting one uses it, even if you end it early."
                : `Configured for ${state.breaksPerDay} × ${state.breakMinutes} min per day. Starting one uses it, even if you end it early.`}
          </p>
        </div>
        {state.breakActive ? (
          <div className="break-controls">
            <span className="break-countdown">
              {state.breakEndsAtMs && state.breakEndsAtMs - Date.now() > 0
                ? `Break ends in ${formatBreakRemaining()}`
                : "Restoring blocking…"}
            </span>
            <button
              className="btn btn-secondary"
              disabled={busy}
              onClick={handleEndBreak}
            >
              End break now
            </button>
          </div>
        ) : (
          <div className="break-controls">
            {canEdit && (
              <>
                <label className="break-field">
                  Times/day
                  <input
                    type="number"
                    min={0}
                    max={20}
                    placeholder="e.g. 2"
                    value={breakTimesInput}
                    disabled={busy}
                    onChange={(e) => setBreakTimesInput(e.target.value)}
                  />
                </label>
                <label className="break-field">
                  Minutes
                  <input
                    type="number"
                    min={1}
                    max={240}
                    placeholder="e.g. 10"
                    value={breakMinutesInput}
                    disabled={busy}
                    onChange={(e) => setBreakMinutesInput(e.target.value)}
                  />
                </label>
                <button
                  className="btn btn-secondary"
                  disabled={busy}
                  onClick={handleSaveBreakSettings}
                >
                  Save
                </button>
              </>
            )}
            {!canEdit && state.breaksPerDay <= 0 ? (
              <button
                className="btn btn-secondary"
                disabled={busy}
                onClick={() => setModalMode("unlock")}
              >
                Unlock to set up
              </button>
            ) : (
              <button
                className="btn btn-primary"
                disabled={busy || state.breaksLeft <= 0}
                title={
                  state.breaksLeft <= 0
                    ? state.breaksPerDay <= 0
                      ? "Daily breaks aren't configured."
                      : "No breaks left today. Your quota resets at midnight."
                    : undefined
                }
                onClick={handleStartBreak}
              >
                {state.breaksPerDay <= 0
                  ? "Breaks not set up"
                  : state.breaksLeft > 0
                    ? `Start ${state.breakMinutes}-min break (${state.breaksLeft} left)`
                    : "No breaks left today"}
              </button>
            )}
          </div>
        )}
      </section>

      <section className="card row-between">
        <div>
          <h2>Require Password to Change Settings</h2>
          <p className="hint">
            When enabled, settings cannot be changed without the password.
          </p>
        </div>
        <label className="switch">
          <input
            type="checkbox"
            checked={state.isPasswordEnabled}
            disabled={busy}
            onChange={(e) => handleTogglePassword(e.target.checked)}
          />
          <span className="slider" />
        </label>
      </section>

      <section className="card row-between">
        <div>
          <h2>Automatic Updates</h2>
          <p className="hint">
            Opt-in to check GitHub Releases for new versions on launch.
          </p>
        </div>
        <div className="update-controls">
          <button
            className="btn btn-secondary"
            disabled={checkingUpdates || installingUpdate}
            onClick={() => void checkForUpdates(false)}
          >
            {checkingUpdates ? "Checking..." : "Check Now"}
          </button>
          <label className="switch">
            <input
              type="checkbox"
              checked={state.autoUpdateEnabled}
              disabled={!canEdit || busy}
              onChange={(e) => handleToggleAutoUpdate(e.target.checked)}
            />
            <span className="slider" />
          </label>
        </div>
      </section>

      {error && <div className="feedback feedback-error">{error}</div>}
      {!error && status && (
        <div className="feedback feedback-ok">{status}</div>
      )}

      <footer className="footer">
        {activeTab === "websites" ? (
          <>
            Add or remove sites, then click <strong>Apply Changes</strong> once
            to update your system hosts file. If Chrome still loads a blocked
            site, disable <strong>Use secure DNS</strong> in Chrome Security
            settings.
          </>
        ) : (
          <>
            Lockbox watches in the background and closes blocked apps
            automatically (no admin password needed). Keep Lockbox running
            for app blocking to stay active.
          </>
        )}
      </footer>

      {modalMode && (
        <div className="modal-backdrop" onClick={closeModal}>
          <div className="modal" onClick={(e) => e.stopPropagation()}>
            <h3>
              {modalMode === "set-password"
                ? "Set Settings Password"
                : modalMode === "disable-password"
                  ? "Disable Password Protection"
                  : "Unlock Settings"}
            </h3>
            <form onSubmit={handleModalSubmit} className="modal-form">
              <input
                type="password"
                autoFocus
                placeholder="Password"
                value={passwordInput}
                onChange={(e) => setPasswordInput(e.target.value)}
              />
              {modalMode === "set-password" && (
                <input
                  type="password"
                  placeholder="Confirm password"
                  value={confirmInput}
                  onChange={(e) => setConfirmInput(e.target.value)}
                />
              )}
              {modalError && (
                <div className="feedback feedback-error">{modalError}</div>
              )}
              <div className="modal-actions">
                <button
                  type="button"
                  className="btn btn-secondary"
                  onClick={closeModal}
                >
                  Cancel
                </button>
                <button type="submit" className="btn btn-primary">
                  {modalMode === "set-password"
                    ? "Enable Password"
                    : modalMode === "disable-password"
                      ? "Disable"
                      : "Unlock"}
                </button>
              </div>
            </form>
          </div>
        </div>
      )}
    </div>
  );
}

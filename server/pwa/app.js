/**
 * Nightly Journal — zero-build mobile-first iOS PWA client.
 *
 * Strictly online-only: no Entries or Recordings are persisted in localStorage,
 * sessionStorage, IndexedDB, or Cache Storage. When the laptop server stops or
 * is unreachable, a clear "Laptop offline" banner is shown.
 */

const MOODS = [
  "grateful",
  "excited",
  "hopeful",
  "reflective",
  "neutral",
  "anxious",
  "frustrated",
  "sad",
];

const MAX_RECORDING_SECONDS = 600;
const SERVER_URL_STORAGE_KEY = "nightly_journal_server_url";

const state = {
  activeTab: "entries",
  online: true,
  serverBaseUrl: "",
  health: null,
  query: "",
  selectedMood: "",
  selectedTag: "",
  entries: [],
  tags: [],
  insights: null,
  weeklyReviews: {
    enabled: false,
    reviews: [],
    busy: false,
    error: "",
    status: "",
    pendingConfirm: null,
  },
  // Pending debounced search, and the id of the newest /entries query (older responses are dropped).
  searchDebounceTimer: null,
  latestEntriesRequestId: 0,
  prompts: [],
  // "loading" until the first /prompts response, then "ready" or "unavailable".
  promptsStatus: "loading",
  promptIndex: 0,
  usePrompt: true,
  activeEntry: null,
  editing: false,
  recording: {
    active: false,
    busy: false,
    mediaRecorder: null,
    stream: null,
    chunks: [],
    startedAt: 0,
    timerId: null,
  },
  draftSession: null,
  auth: {
    authenticated: true,
    via: "localhost",
    isLocalhost: false,
    revoked: false,
    device: null,
  },
  vault: {
    enabled: false,
    locked: false,
    idleLockSecs: 900,
  },
  // Bumped by every explicit lock/unlock so an older /vault/status response can't undo it.
  vaultTransitionCount: 0,
  // Mood chart points kept for resize redraws (include Entry titles; cleared on lock).
  moodChart: { points: [], renderedWidth: 0 },
};

const els = {
  connectionDot: document.getElementById("connection-dot"),
  connectionLabel: document.getElementById("connection-label"),
  offlineBanner: document.getElementById("offline-banner"),
  offlineRetryBtn: document.getElementById("offline-retry-btn"),

  appMain: document.getElementById("app-main"),
  bottomTabBar: document.getElementById("bottom-tab-bar"),
  authGate: document.getElementById("auth-gate"),
  authGateTitle: document.getElementById("auth-gate-title"),
  authGateCopy: document.getElementById("auth-gate-copy"),
  authGateError: document.getElementById("auth-gate-error"),
  authGateStatus: document.getElementById("auth-gate-status"),
  pairingForm: document.getElementById("pairing-form"),
  pairingTokenInput: document.getElementById("pairing-token-input"),
  pairingLabelInput: document.getElementById("pairing-label-input"),
  pairingSubmitBtn: document.getElementById("pairing-submit-btn"),
  authRecheckBtn: document.getElementById("auth-recheck-btn"),
  authCaProfileLink: document.getElementById("auth-ca-profile-link"),
  deviceSessionCopy: document.getElementById("device-session-copy"),
  openAdminUiLink: document.getElementById("open-admin-ui-link"),
  vaultGate: document.getElementById("vault-gate"),
  vaultGateError: document.getElementById("vault-gate-error"),
  vaultGateStatus: document.getElementById("vault-gate-status"),
  vaultUnlockForm: document.getElementById("vault-unlock-form"),
  vaultPassphraseInput: document.getElementById("vault-passphrase-input"),
  vaultUnlockSubmitBtn: document.getElementById("vault-unlock-submit-btn"),
  vaultSettingsCopy: document.getElementById("vault-settings-copy"),
  vaultSettingsError: document.getElementById("vault-settings-error"),
  pwaLockJournalBtn: document.getElementById("pwa-lock-journal-btn"),

  tabButtons: Array.from(document.querySelectorAll(".tab-btn")),
  tabPanels: Array.from(document.querySelectorAll("[data-tab-panel]")),

  archiveView: document.getElementById("archive-view"),
  searchInput: document.getElementById("search-input"),
  moodFilterBar: document.getElementById("mood-filter-bar"),
  tagFilterBar: document.getElementById("tag-filter-bar"),
  clearFiltersBtn: document.getElementById("clear-filters-btn"),
  entriesStatus: document.getElementById("entries-status"),
  entriesList: document.getElementById("entries-list"),

  detailView: document.getElementById("entry-detail-view"),
  detailBackBtn: document.getElementById("detail-back-btn"),
  detailReadActions: document.getElementById("detail-read-actions"),
  detailProcessing: document.getElementById("detail-processing"),
  compareHeading: document.getElementById("compare-heading"),
  saveEditBtn: document.getElementById("save-edit-btn"),
  detailEditBtn: document.getElementById("detail-edit-btn"),
  detailDeleteBtn: document.getElementById("detail-delete-btn"),
  deleteConfirmBar: document.getElementById("delete-confirm-bar"),
  confirmDeleteBtn: document.getElementById("confirm-delete-btn"),
  cancelDeleteBtn: document.getElementById("cancel-delete-btn"),
  detailError: document.getElementById("detail-error"),

  detailReadMode: document.getElementById("detail-read-mode"),
  detailJournalDay: document.getElementById("detail-journal-day"),
  detailMood: document.getElementById("detail-mood"),
  detailEdited: document.getElementById("detail-edited"),
  detailTitle: document.getElementById("detail-title"),
  detailPrompt: document.getElementById("detail-prompt"),
  detailTags: document.getElementById("detail-tags"),
  detailSummary: document.getElementById("detail-summary"),
  detailActionItemsSection: document.getElementById("detail-action-items-section"),
  detailActionItems: document.getElementById("detail-action-items"),
  detailTranscriptDetails: document.getElementById("detail-transcript-details"),
  detailTranscript: document.getElementById("detail-transcript"),

  detailEditForm: document.getElementById("detail-edit-form"),
  editTitle: document.getElementById("edit-title"),
  editMood: document.getElementById("edit-mood"),
  editTags: document.getElementById("edit-tags"),
  editSummary: document.getElementById("edit-summary"),
  editActionItems: document.getElementById("edit-action-items"),
  cancelEditBtn: document.getElementById("cancel-edit-btn"),

  recordPromptCard: document.getElementById("record-prompt-card"),
  togglePromptBtn: document.getElementById("toggle-prompt-btn"),
  promptPreview: document.getElementById("prompt-preview"),
  nextPromptBtn: document.getElementById("next-prompt-btn"),

  recorderCard: document.getElementById("recorder-card"),
  recordReadinessCopy: document.getElementById("record-readiness-copy"),
  recordTimer: document.getElementById("record-timer"),
  recordToggleBtn: document.getElementById("record-toggle-btn"),
  recordToggleLabel: document.getElementById("record-toggle-label"),
  recordStatus: document.getElementById("record-status"),
  recordError: document.getElementById("record-error"),

  transcriptRecoveryCard: document.getElementById("transcript-recovery-card"),
  processErrorCopy: document.getElementById("process-error-copy"),
  recoveryTranscript: document.getElementById("recovery-transcript"),
  returnDraftBtn: document.getElementById("return-draft-btn"),
  restoreDraftBtn: document.getElementById("restore-draft-btn"),
  retryProcessBtn: document.getElementById("retry-process-btn"),
  discardTranscriptBtn: document.getElementById("discard-transcript-btn"),

  draftReviewCard: document.getElementById("draft-review-card"),
  draftPromptBadge: document.getElementById("draft-prompt-badge"),
  draftError: document.getElementById("draft-error"),
  draftReviewForm: document.getElementById("draft-review-form"),
  draftTitle: document.getElementById("draft-title"),
  draftMood: document.getElementById("draft-mood"),
  draftTags: document.getElementById("draft-tags"),
  draftSummary: document.getElementById("draft-summary"),
  draftActionItems: document.getElementById("draft-action-items"),
  saveDraftBtn: document.getElementById("save-draft-btn"),
  reprocessDraftBtn: document.getElementById("reprocess-draft-btn"),
  discardDraftBtn: document.getElementById("discard-draft-btn"),
  draftTranscript: document.getElementById("draft-transcript"),

  insightsStatus: document.getElementById("insights-status"),
  insightsBody: document.getElementById("insights-body"),
  insightsStreakValue: document.getElementById("insights-streak-value"),
  insightsStreakNote: document.getElementById("insights-streak-note"),
  insightsTotalEntries: document.getElementById("insights-total-entries"),
  insightsTotalWords: document.getElementById("insights-total-words"),
  insightsEmpty: document.getElementById("insights-empty"),
  insightsMoodSection: document.getElementById("insights-mood-section"),
  insightsMoodChart: document.getElementById("insights-mood-chart"),
  insightsTagsSection: document.getElementById("insights-tags-section"),
  insightsTagsList: document.getElementById("insights-tags-list"),
  insightsTagsToggle: document.getElementById("insights-tags-toggle"),

  weeklyReviewsToggle: document.getElementById("weekly-reviews-toggle"),
  weeklyReviewsToolbar: document.getElementById("weekly-reviews-toolbar"),
  weeklyReviewsSyncBtn: document.getElementById("weekly-reviews-sync-btn"),
  weeklyReviewsError: document.getElementById("weekly-reviews-error"),
  weeklyReviewsStatus: document.getElementById("weekly-reviews-status"),
  weeklyReviewsList: document.getElementById("weekly-reviews-list"),

  healthOverall: document.getElementById("health-overall"),
  healthTranscription: document.getElementById("health-transcription"),
  healthProcessing: document.getElementById("health-processing"),

  activeServerUrl: document.getElementById("active-server-url"),
  serverUrlForm: document.getElementById("server-url-form"),
  serverUrlInput: document.getElementById("server-url-input"),
  serverUrlError: document.getElementById("server-url-error"),
  serverUrlStatus: document.getElementById("server-url-status"),
  resetServerUrlBtn: document.getElementById("reset-server-url-btn"),
  caProfileDownloadLink: document.getElementById("ca-profile-download-link"),
};

function normalizeServerBaseUrl(raw) {
  const trimmed = String(raw || "").trim();
  if (!trimmed) {
    return "";
  }
  let parsed;
  try {
    parsed = new URL(trimmed);
  } catch {
    throw new Error("Enter a valid http:// or https:// server URL.");
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
    throw new Error("Server URL must start with http:// or https://.");
  }
  if (!parsed.host) {
    throw new Error("Server URL must include a hostname.");
  }
  if (parsed.username || parsed.password) {
    throw new Error("Server URL must not contain embedded credentials.");
  }
  const cleanPath = parsed.pathname.replace(/\/+$/, "");
  return `${parsed.origin}${cleanPath}`;
}

function loadServerUrlOverride() {
  try {
    const saved = localStorage.getItem(SERVER_URL_STORAGE_KEY);
    if (!saved) {
      state.serverBaseUrl = "";
      return;
    }
    state.serverBaseUrl = normalizeServerBaseUrl(saved);
  } catch {
    state.serverBaseUrl = "";
  }
}

function persistServerUrlOverride(normalizedUrl) {
  try {
    if (normalizedUrl) {
      localStorage.setItem(SERVER_URL_STORAGE_KEY, normalizedUrl);
    } else {
      localStorage.removeItem(SERVER_URL_STORAGE_KEY);
    }
  } catch {
    // Ignore storage failures (e.g. private browsing restrictions)
  }
  state.serverBaseUrl = normalizedUrl;
}

function apiUrl(path) {
  return state.serverBaseUrl ? `${state.serverBaseUrl}${path}` : path;
}

function renderServerUrlSettings() {
  if (!els.activeServerUrl) return;
  els.activeServerUrl.textContent = state.serverBaseUrl || window.location.origin;
  els.serverUrlInput.value = state.serverBaseUrl;
  els.resetServerUrlBtn.hidden = !state.serverBaseUrl;
  if (els.caProfileDownloadLink) {
    els.caProfileDownloadLink.setAttribute(
      "href",
      apiUrl("/setup/ca.mobileconfig")
    );
  }
  if (els.authCaProfileLink) {
    els.authCaProfileLink.setAttribute(
      "href",
      apiUrl("/setup/ca.mobileconfig")
    );
  }
}

function handleServerUrlSubmit(event) {
  event.preventDefault();
  els.serverUrlError.hidden = true;
  els.serverUrlStatus.hidden = true;

  let normalized;
  try {
    normalized = normalizeServerBaseUrl(els.serverUrlInput.value);
  } catch (err) {
    els.serverUrlError.textContent = err.message;
    els.serverUrlError.hidden = false;
    return;
  }

  persistServerUrlOverride(normalized);
  renderServerUrlSettings();
  els.serverUrlStatus.textContent = normalized
    ? `Saved server URL override: ${normalized}`
    : "Using default server origin.";
  els.serverUrlStatus.hidden = false;
  refreshAll();
}

function handleServerUrlReset() {
  els.serverUrlError.hidden = true;
  persistServerUrlOverride("");
  renderServerUrlSettings();
  els.serverUrlStatus.textContent = "Reset to default server origin.";
  els.serverUrlStatus.hidden = false;
  refreshAll();
}

function setOnlineStatus(isOnline) {
  const wasOffline = !state.online;
  state.online = isOnline;
  els.offlineBanner.hidden = isOnline;
  els.connectionDot.classList.toggle("is-online", isOnline);
  els.connectionDot.classList.toggle("is-offline", !isOnline);
  els.connectionLabel.textContent = isOnline ? "Laptop online" : "Laptop offline";
  if (wasOffline && isOnline) {
    if (state.auth.authenticated) {
      checkVaultStatus().then((unlocked) => {
        if (unlocked) {
          loadEntries();
          loadTags();
          loadPrompts();
          loadInsights();
          loadWeeklyReviews();
        }
      });
    } else {
      checkAuthSession();
    }
  }
}

function clearSensitiveInMemoryState() {
  ++state.latestEntriesRequestId;
  ++insightsRequest;
  insightsDates = null;
  clearDate.hidden = true;
  clearDate.textContent = "";
  ++calendarRequest;
  calendar.open = false;
  days.replaceChildren();
  month = null;
  savedDays.clear();
  archiveDates = null;
  els.insightsBody.hidden = true;
  els.insightsTagsList.replaceChildren();
  ++trashRequest;
  trash.open = false;
  trashList.replaceChildren();
  state.entries = [];
  state.tags = [];
  state.insights = null;
  closeEntryDetail(false);
  resetDraftSession();
  state.weeklyReviews.reviews = [];
  clearMoodChart();
  if (els.entriesList) els.entriesList.textContent = "";
  if (els.weeklyReviewsList) els.weeklyReviewsList.textContent = "";
}

function renderDeviceSessionCard() {
  if (!els.deviceSessionCopy) return;
  if (state.auth.via === "cookie" || state.auth.via === "bearer") {
    const label = state.auth.device?.label || "Paired Device";
    els.deviceSessionCopy.textContent = `Paired as "${label}". Revoke anytime from your laptop's localhost admin page.`;
  } else if (state.auth.isLocalhost) {
    els.deviceSessionCopy.textContent =
      "Connected directly from localhost on your laptop.";
  } else {
    els.deviceSessionCopy.textContent = "Not paired.";
  }
  if (els.openAdminUiLink) {
    els.openAdminUiLink.hidden = !state.auth.isLocalhost;
  }
}

function showAuthGate({ revoked = false, errorMessage = "", statusMessage = "" } = {}) {
  state.auth.authenticated = false;
  state.auth.revoked = revoked;
  state.auth.device = null;
  clearSensitiveInMemoryState();

  if (els.appMain) els.appMain.hidden = true;
  if (els.bottomTabBar) els.bottomTabBar.hidden = true;
  if (els.vaultGate) els.vaultGate.hidden = true;
  if (els.authGate) els.authGate.hidden = false;

  if (els.authGateTitle) {
    els.authGateTitle.textContent = revoked
      ? "Session revoked"
      : "Pair this device";
  }
  if (els.authGateError) {
    els.authGateError.textContent = errorMessage;
    els.authGateError.hidden = !errorMessage;
  }
  if (els.authGateStatus) {
    els.authGateStatus.textContent = statusMessage;
    els.authGateStatus.hidden = !statusMessage;
  }
  renderDeviceSessionCard();
}

function hideAuthGate() {
  if (els.authGate) els.authGate.hidden = true;
  if (!(state.vault.enabled && state.vault.locked)) {
    if (els.appMain) els.appMain.hidden = false;
    if (els.bottomTabBar) els.bottomTabBar.hidden = false;
  }
  if (els.authGateError) els.authGateError.hidden = true;
  if (els.authGateStatus) els.authGateStatus.hidden = true;
  renderDeviceSessionCard();
}

function renderVaultSettingsCard() {
  if (!els.vaultSettingsCopy) return;
  if (!state.vault.enabled) {
    els.vaultSettingsCopy.textContent =
      "Plaintext mode. Enable opt-in passphrase encryption from your laptop's localhost admin page (/admin).";
    if (els.pwaLockJournalBtn) els.pwaLockJournalBtn.hidden = true;
  } else if (state.vault.locked) {
    els.vaultSettingsCopy.textContent =
      "Journal is encrypted and currently locked.";
    if (els.pwaLockJournalBtn) els.pwaLockJournalBtn.hidden = true;
  } else {
    els.vaultSettingsCopy.textContent =
      `Encrypted at rest · Unlocked in laptop RAM (auto-locks after ${state.vault.idleLockSecs}s idle).`;
    if (els.pwaLockJournalBtn) els.pwaLockJournalBtn.hidden = false;
  }
}

function showVaultGate({ errorMessage = "", statusMessage = "" } = {}) {
  state.vault.enabled = true;
  state.vault.locked = true;
  clearSensitiveInMemoryState();

  if (els.appMain) els.appMain.hidden = true;
  if (els.bottomTabBar) els.bottomTabBar.hidden = true;
  if (els.vaultGate && state.auth.authenticated) {
    els.vaultGate.hidden = false;
  }
  if (els.vaultGateError) {
    els.vaultGateError.textContent = errorMessage;
    els.vaultGateError.hidden = !errorMessage;
  }
  if (els.vaultGateStatus) {
    els.vaultGateStatus.textContent = statusMessage;
    els.vaultGateStatus.hidden = !statusMessage;
  }
  renderVaultSettingsCard();
}

function hideVaultGate() {
  if (els.vaultGate) els.vaultGate.hidden = true;
  if (state.auth.authenticated) {
    if (els.appMain) els.appMain.hidden = false;
    if (els.bottomTabBar) els.bottomTabBar.hidden = false;
  }
  if (els.vaultGateError) els.vaultGateError.hidden = true;
  if (els.vaultGateStatus) els.vaultGateStatus.hidden = true;
  renderVaultSettingsCard();
}

// Marks an explicit lock/unlock so in-flight status checks from before it are ignored.
function beginVaultTransition() {
  state.vaultTransitionCount += 1;
}

async function checkVaultStatus() {
  const transitionAtRequest = state.vaultTransitionCount;
  try {
    const status = await apiFetch("/vault/status", { skipVaultGate: true });
    if (transitionAtRequest !== state.vaultTransitionCount) {
      // The Author locked or unlocked while this check was in flight; that action wins.
      return !(state.vault.enabled && state.vault.locked);
    }
    state.vault = {
      enabled: Boolean(status?.enabled),
      locked: Boolean(status?.locked),
      idleLockSecs: Number(status?.idle_lock_secs || 900),
    };
    if (state.vault.enabled && state.vault.locked) {
      showVaultGate();
      return false;
    }
    hideVaultGate();
    return true;
  } catch {
    return false;
  }
}

async function submitVaultUnlock(rawPassphrase) {
  const passphrase = String(rawPassphrase || "");
  if (!passphrase) {
    showVaultGate({ errorMessage: "Enter your journal passphrase." });
    return false;
  }

  beginVaultTransition();
  if (els.vaultUnlockSubmitBtn) els.vaultUnlockSubmitBtn.disabled = true;
  if (els.vaultGateError) els.vaultGateError.hidden = true;
  if (els.vaultGateStatus) {
    els.vaultGateStatus.textContent = "Unlocking journal in laptop RAM…";
    els.vaultGateStatus.hidden = false;
  }

  try {
    const status = await apiFetch("/vault/unlock", {
      method: "POST",
      skipAuthGate: true,
      skipVaultGate: true,
      body: JSON.stringify({ passphrase }),
    });
    state.vault = {
      enabled: Boolean(status?.enabled),
      locked: Boolean(status?.locked),
      idleLockSecs: Number(status?.idle_lock_secs || 900),
    };
    hideVaultGate();
    await refreshAll();
    return true;
  } catch (err) {
    showVaultGate({
      errorMessage: err.message || "Incorrect passphrase.",
    });
    return false;
  } finally {
    if (els.vaultPassphraseInput) els.vaultPassphraseInput.value = "";
    if (els.vaultUnlockSubmitBtn) els.vaultUnlockSubmitBtn.disabled = false;
  }
}

async function lockJournalFromPwa() {
  if (els.vaultSettingsError) els.vaultSettingsError.hidden = true;
  if (els.pwaLockJournalBtn) els.pwaLockJournalBtn.disabled = true;
  beginVaultTransition();
  try {
    await apiFetch("/vault/lock", {
      method: "POST",
      skipVaultGate: true,
    });
    showVaultGate({
      statusMessage: "Journal locked. Enter your passphrase to unlock.",
    });
  } catch (err) {
    if (els.vaultSettingsError) {
      els.vaultSettingsError.textContent = err.message || "Could not lock journal.";
      els.vaultSettingsError.hidden = false;
    }
  } finally {
    if (els.pwaLockJournalBtn) els.pwaLockJournalBtn.disabled = false;
  }
}

async function completePairing(rawToken, rawLabel) {
  const token = String(rawToken || "").trim();
  if (!token) {
    showAuthGate({
      revoked: state.auth.revoked,
      errorMessage: "Enter a one-time pairing code from your laptop.",
    });
    return false;
  }

  if (els.pairingSubmitBtn) els.pairingSubmitBtn.disabled = true;
  if (els.authGateError) els.authGateError.hidden = true;
  if (els.authGateStatus) {
    els.authGateStatus.textContent = "Completing device pairing…";
    els.authGateStatus.hidden = false;
  }

  try {
    const label = String(rawLabel || "").trim();
    const data = await apiFetch("/auth/pair", {
      method: "POST",
      skipAuthGate: true,
      body: JSON.stringify(label ? { token, label } : { token }),
    });
    state.auth = {
      authenticated: true,
      via: "cookie",
      isLocalhost: state.auth.isLocalhost,
      revoked: false,
      device: data?.device || null,
    };
    if (els.pairingTokenInput) els.pairingTokenInput.value = "";
    hideAuthGate();
    await refreshAll();
    return true;
  } catch (err) {
    showAuthGate({
      revoked: state.auth.revoked,
      errorMessage:
        err.message ||
        "Pairing code is invalid, already used, or expired. Generate a new QR code on your laptop.",
    });
    return false;
  } finally {
    if (els.pairingSubmitBtn) els.pairingSubmitBtn.disabled = false;
  }
}

async function checkAuthSession() {
  try {
    const session = await apiFetch("/auth/session", { skipAuthGate: true });
    state.auth = {
      authenticated: Boolean(session?.authenticated),
      via: session?.via || "none",
      isLocalhost: Boolean(session?.is_localhost),
      revoked: Boolean(session?.revoked),
      device: session?.device || null,
    };
    if (state.auth.authenticated) {
      hideAuthGate();
      return true;
    }
    showAuthGate({
      revoked: state.auth.revoked,
      errorMessage: state.auth.revoked
        ? "This device's session was revoked or is no longer valid. Scan a new QR pairing code from your laptop."
        : "",
    });
    return false;
  } catch {
    return false;
  }
}

async function apiFetch(path, options = {}) {
  const { skipAuthGate = false, skipVaultGate = false, ...fetchOptions } = options;
  try {
    const isFormData =
      typeof FormData !== "undefined" && fetchOptions.body instanceof FormData;
    const response = await fetch(apiUrl(path), {
      cache: "no-store",
      credentials: "include",
      ...fetchOptions,
      headers: {
        ...(fetchOptions.body && !isFormData
          ? { "Content-Type": "application/json" }
          : {}),
        ...(fetchOptions.headers || {}),
      },
    });
    setOnlineStatus(true);
    const contentType = response.headers.get("content-type") || "";
    const data = contentType.includes("application/json")
      ? await response.json()
      : null;
    if (!response.ok) {
      const message =
        data?.error?.message || data?.detail || `Request failed (${response.status})`;
      if (response.status === 401 && !skipAuthGate) {
        showAuthGate({
          revoked: true,
          errorMessage: message,
        });
      } else if (response.status === 423 && !skipVaultGate) {
        showVaultGate({
          errorMessage: message,
        });
      }
      const error = new Error(message);
      error.status = response.status;
      error.payload = data;
      throw error;
    }
    return data;
  } catch (err) {
    if (err instanceof TypeError) {
      setOnlineStatus(false);
    }
    throw err;
  }
}

function renderMoodFilterBar() {
  els.moodFilterBar.textContent = "";
  for (const mood of MOODS) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "filter-chip";
    btn.dataset.mood = mood;
    btn.textContent = mood.charAt(0).toUpperCase() + mood.slice(1);
    btn.setAttribute("aria-pressed", String(state.selectedMood === mood));
    if (state.selectedMood === mood) {
      btn.classList.add("is-active");
    }
    btn.addEventListener("click", () => {
      state.selectedMood = state.selectedMood === mood ? "" : mood;
      renderMoodFilterBar();
      loadEntriesNow();
    });
    els.moodFilterBar.appendChild(btn);
  }
}

function renderTagFilterBar() {
  els.tagFilterBar.textContent = "";
  els.tagFilterBar.hidden = state.tags.length === 0;
  for (const tag of state.tags) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "filter-chip";
    btn.dataset.tag = tag;
    btn.textContent = `#${tag}`;
    btn.setAttribute("aria-pressed", String(state.selectedTag === tag));
    if (state.selectedTag === tag) {
      btn.classList.add("is-active");
    }
    btn.addEventListener("click", () => {
      state.selectedTag = state.selectedTag === tag ? "" : tag;
      renderTagFilterBar();
      loadEntriesNow();
    });
    els.tagFilterBar.appendChild(btn);
  }
}

function updateClearFiltersVisibility() {
  const hasFilters = Boolean(state.query || state.selectedMood || state.selectedTag);
  els.clearFiltersBtn.hidden = !hasFilters;
}

function renderEntriesList() {
  els.entriesList.textContent = "";

  if (!state.entries.length) {
    const hasFilters = Boolean(archiveDates || state.query || state.selectedMood || state.selectedTag);
    els.entriesStatus.textContent = hasFilters
      ? "No entries match your filters."
      : "No entries yet.";
    return;
  }

  els.entriesStatus.textContent = `${state.entries.length} ${
    state.entries.length === 1 ? "entry" : "entries"
  }`;

  const groups = new Map();
  for (const entry of state.entries) {
    const day = entry.journal_day;
    if (!groups.has(day)) {
      groups.set(day, []);
    }
    groups.get(day).push(entry);
  }

  for (const [journalDay, items] of groups.entries()) {
    const section = document.createElement("section");
    section.className = "day-group";
    section.dataset.journalDay = journalDay;

    const heading = document.createElement("h2");
    heading.className = "day-group-heading";
    heading.textContent = journalDay;
    section.appendChild(heading);

    const list = document.createElement("div");
    list.className = "day-group-list";

    for (const item of items) {
      const card = document.createElement("button");
      card.type = "button";
      card.className = "entry-card";
      card.dataset.entryId = item.id;

      const top = document.createElement("div");
      top.className = "entry-card-top";

      const title = document.createElement("span");
      title.className = "entry-card-title";
      title.textContent = item.title;

      const mood = document.createElement("span");
      mood.className = "mood-pill";
      mood.textContent = item.mood;

      top.append(title, mood);
      card.appendChild(top);

      if (item.tags && item.tags.length) {
        const tagRow = document.createElement("div");
        tagRow.className = "tag-list";
        for (const tag of item.tags) {
          const span = document.createElement("span");
          span.className = "tag-pill";
          span.textContent = `#${tag}`;
          tagRow.appendChild(span);
        }
        card.appendChild(tagRow);
      }

      card.addEventListener("click", () => openEntryDetail(item.id));
      list.appendChild(card);
    }

    section.appendChild(list);
    els.entriesList.appendChild(section);
  }
}

// Run the Entries query immediately for the live search text, cancelling any pending
// debounced search so a filter tap never races a stale or duplicate request.
function loadEntriesNow() {
  clearTimeout(state.searchDebounceTimer);
  state.query = els.searchInput.value;
  updateClearFiltersVisibility();
  return loadEntries();
}

const calendar = document.getElementById("calendar");
const days = document.getElementById("days");
const clearDate = document.getElementById("clear-date");
let month = null;
let savedDays = new Set();
let calendarRequest = 0;
let archiveDates = null;

function renderCalendar() {
  document.getElementById("month").textContent = month.toLocaleDateString(undefined, {
    month: "long", year: "numeric", timeZone: "UTC",
  });
  days.replaceChildren();
  for (const name of ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"]) {
    const label = document.createElement("span");
    label.textContent = name;
    days.append(label);
  }
  const date = new Date(month);
  while (date.getUTCMonth() === month.getUTCMonth()) {
    const day = date.toISOString().slice(0, 10);
    const button = document.createElement("button");
    button.dataset.day = day;
    button.textContent = date.getUTCDate();
    if (date.getUTCDate() === 1) button.style.gridColumnStart = (date.getUTCDay() + 6) % 7 + 1;
    button.classList.toggle("saved", savedDays.has(day));
    button.setAttribute("aria-label", day + (savedDays.has(day) ? ", has Entries" : ", empty"));
    button.setAttribute("aria-pressed", String(archiveDates?.start === day && archiveDates.end === day));
    button.onclick = () => {
      archiveDates = { start: day, end: day };
      loadEntriesNow();
      renderCalendar();
      days.querySelector(`[data-day="${day}"]`).focus();
    };
    days.append(button);
    date.setUTCDate(date.getUTCDate() + 1);
  }
}

async function loadCalendar() {
  const request = ++calendarRequest;
  if (!calendar.open) return;
  try {
    const entries = await apiFetch("/entries");
    if (request !== calendarRequest) return;
    savedDays = new Set(entries.map(entry => entry.journal_day));
    const initial = entries[0]?.journal_day || state.insights?.current_journal_day || new Date().toISOString();
    month ??= new Date(initial.slice(0, 7) + "-01");
    renderCalendar();
  } catch (err) {
    if (request === calendarRequest) days.textContent = err.message;
  }
}

calendar.ontoggle = loadCalendar;
for (const [id, offset] of [["prev-month", -1], ["next-month", 1]]) {
  document.getElementById(id).onclick = () => {
    if (!month) return;
    month.setUTCMonth(month.getUTCMonth() + offset);
    renderCalendar();
  };
}
clearDate.onclick = () => {
  archiveDates = null;
  if (month) renderCalendar();
  loadEntriesNow();
};

const trash = document.getElementById("trash");
const trashList = document.getElementById("trash-list");
const trashStatus = document.getElementById("trash-status");
let trashRequest = 0;

async function loadTrash() {
  const request = ++trashRequest;
  trashList.replaceChildren();
  if (!trash.open) return;
  trashStatus.textContent = "Loading Trash…";
  try {
    const deleted = await apiFetch("/trash");
    if (request !== trashRequest) return;
    trashStatus.textContent = deleted.length ? "Deleted Entries" : "Trash is empty.";
    for (const entry of deleted) {
      const row = document.createElement("div");
      row.className = "section-header";
      const label = document.createElement("span");
      label.textContent = entry.journal_day + " · " + entry.title;
      const button = document.createElement("button");
      button.className = "text-btn";
      button.textContent = "Restore";
      button.setAttribute("aria-label", "Restore " + entry.title);
      button.onclick = async () => {
        button.disabled = true;
        try {
          await apiFetch("/trash/" + entry.id + "/restore", { method: "POST" });
          await refreshJournal();
        } catch (err) {
          if (request === trashRequest) trashStatus.textContent = err.message;
          button.disabled = false;
        }
      };
      row.append(label, button);
      trashList.append(row);
    }
  } catch (err) {
    if (request === trashRequest) trashStatus.textContent = err.message;
  }
}
trash.addEventListener("toggle", loadTrash);

function refreshJournal() {
  return Promise.all([loadEntries(), loadCalendar(), loadTrash(), loadTags(), loadInsights(), loadWeeklyReviews()]);
}

async function loadEntries() {
  clearDate.hidden = !archiveDates;
  if (archiveDates) {
    const { start, end } = archiveDates;
    clearDate.textContent = (start === end ? start : start + " – " + end) + " · Clear date";
  }
  const requestId = ++state.latestEntriesRequestId;
  const params = new URLSearchParams();
  if (state.query.trim()) params.set("q", state.query.trim());
  if (state.selectedMood) params.set("mood", state.selectedMood);
  if (state.selectedTag) params.set("tag", state.selectedTag);
  const qs = params.toString() ? `?${params.toString()}` : "";

  try {
    const entries = await apiFetch(`/entries${qs}`);
    // A newer query was issued while this one was in flight; its result wins.
    if (requestId !== state.latestEntriesRequestId) return;
    state.entries = archiveDates ? entries.filter(({ journal_day }) =>
      journal_day >= archiveDates.start && journal_day <= archiveDates.end
    ) : entries;
    renderEntriesList();
  } catch (err) {
    if (requestId !== state.latestEntriesRequestId) return;
    if (!state.online) {
      els.entriesStatus.textContent = "Laptop offline — unable to load entries.";
    } else {
      els.entriesStatus.textContent = err.message || "Failed to load entries.";
    }
  }
}

async function loadTags() {
  try {
    state.tags = await apiFetch("/tags");
    renderTagFilterBar();
  } catch {
    // Offline banner handles unreachable state
  }
}

function formatValenceLabel(valence) {
  if (valence > 0) return "+1";
  if (valence < 0) return "−1";
  return "0";
}

function formatJournalDayShort(isoDate) {
  const parts = String(isoDate || "").split("-").map(Number);
  if (parts.length !== 3 || parts.some((n) => !Number.isFinite(n))) {
    return String(isoDate || "");
  }
  const dt = new Date(parts[0], parts[1] - 1, parts[2]);
  return dt.toLocaleDateString(undefined, { month: "short", day: "numeric" });
}

// The chart is drawn in real CSS pixels at its container's width (re-rendered on resize)
// rather than stretching a fixed viewBox, so height, dots and labels keep the same size on
// phones and desktops.
const MOOD_CHART_HEIGHT = 190;
const MOOD_CHART_MIN_WIDTH = 280;
const MOOD_CHART_AXIS_LABEL_X = 28; // right edge of the "+1 / 0 / −1" labels
const MOOD_CHART_LABEL_GAP = 14; // clear space between those labels and the leftmost dot
const MOOD_CHART_DOT_RADIUS = 6;
const MOOD_CHART_HIT_RADIUS = 22; // 44px touch target around each dot

function moodChartWidth() {
  return Math.max(MOOD_CHART_MIN_WIDTH, Math.round(els.insightsMoodChart.clientWidth) || 360);
}

// Drops the rendered chart and the points kept for resize redraws (they include Entry titles).
function clearMoodChart() {
  state.moodChart.points = [];
  if (els.insightsMoodChart) els.insightsMoodChart.replaceChildren();
}

// Coordinates are chronological. Chain touching targets on each Valence row
// so even a tap in the intersection always offers every affected Entry.
function moodGroups(coordinates) {
  const rows = new Map();
  return coordinates.map(({ x, y, point }) => {
    const previous = rows.get(y);
    const group = previous && x - previous.x <= 2 * MOOD_CHART_HIT_RADIUS ? previous.group : [];
    group.push(point);
    rows.set(y, { x, group });
    return group;
  });
}

function chooseMoodEntry(group) {
  const open = point => {
    switchTab("entries");
    openEntryDetail(point.entry_id, "insights");
  };
  if (group.length === 1) return open(group[0]);

  const dialog = document.createElement("dialog");
  dialog.className = "mood-choices";
  dialog.setAttribute("aria-label", "Choose an Entry");
  dialog.textContent = "Choose an Entry";
  group.forEach((point, index) => {
    const button = document.createElement("button");
    button.className = "btn-secondary";
    button.dataset.entryId = point.entry_id;
    button.textContent = `${index + 1}. ${point.title} · ${point.mood} · ${new Date(point.created_at).toLocaleString()}`;
    button.onclick = () => {
      dialog.close();
      open(point);
    };
    dialog.append(button);
  });
  const cancel = document.createElement("button");
  cancel.className = "text-btn";
  cancel.textContent = "Cancel";
  cancel.onclick = () => dialog.close();
  dialog.append(cancel);
  dialog.onclose = () => dialog.remove();
  els.insightsMoodChart.append(dialog);
  dialog.showModal();
}

function renderMoodChart(points) {
  const svgNs = "http://www.w3.org/2000/svg";
  const width = moodChartWidth();
  state.moodChart = { points, renderedWidth: width };
  const focusedEntryId = els.insightsMoodChart.contains(document.activeElement)
    ? document.activeElement.dataset.entryId
    : null;
  const height = MOOD_CHART_HEIGHT;
  // Keep the leftmost dot clear of the axis labels and every hit area inside the SVG.
  const plotLeft = MOOD_CHART_AXIS_LABEL_X + MOOD_CHART_LABEL_GAP + MOOD_CHART_DOT_RADIUS;
  const plotRight = width - MOOD_CHART_HIT_RADIUS;
  const yByValence = { 1: 26, 0: 88, "-1": 150 };

  const svg = document.createElementNS(svgNs, "svg");
  svg.setAttribute("class", "mood-chart-svg");
  svg.setAttribute("viewBox", `0 0 ${width} ${height}`);
  // A labelled group (not "img", whose children are presentational) so the point buttons stay
  // reachable by assistive technology.
  svg.setAttribute("role", "group");
  svg.setAttribute(
    "aria-label",
    `Mood over time across ${points.length} ${points.length === 1 ? "Entry" : "Entries"} on the fixed Valence scale`
  );

  for (const valence of [1, 0, -1]) {
    const y = yByValence[String(valence)];
    const line = document.createElementNS(svgNs, "line");
    line.setAttribute(
      "class",
      valence === 0
        ? "mood-chart-gridline mood-chart-gridline--zero"
        : "mood-chart-gridline"
    );
    line.setAttribute("x1", String(plotLeft));
    line.setAttribute("x2", String(plotRight));
    line.setAttribute("y1", String(y));
    line.setAttribute("y2", String(y));
    svg.appendChild(line);

    const text = document.createElementNS(svgNs, "text");
    text.setAttribute("class", "mood-chart-axis-label");
    text.setAttribute("x", String(MOOD_CHART_AXIS_LABEL_X));
    text.setAttribute("y", String(y + 4));
    text.setAttribute("text-anchor", "end");
    text.textContent = formatValenceLabel(valence);
    svg.appendChild(text);
  }

  const timestamps = points.map((point) => Date.parse(point.created_at));
  const hasValidTimestamps = timestamps.every(Number.isFinite);
  const minTs = hasValidTimestamps ? Math.min(...timestamps) : 0;
  const maxTs = hasValidTimestamps ? Math.max(...timestamps) : 0;
  const timeSpan = maxTs - minTs;

  const coordinates = points.map((point, index) => {
    let x;
    if (points.length === 1 || (hasValidTimestamps && timeSpan === 0)) {
      x = (plotLeft + plotRight) / 2;
    } else if (hasValidTimestamps && timeSpan > 0) {
      x =
        plotLeft +
        ((timestamps[index] - minTs) / timeSpan) * (plotRight - plotLeft);
    } else {
      x = plotLeft + (index / (points.length - 1)) * (plotRight - plotLeft);
    }
    const y = yByValence[String(point.valence)] ?? yByValence["0"];
    return { x, y, point };
  });

  if (coordinates.length > 1) {
    const polyline = document.createElementNS(svgNs, "polyline");
    polyline.setAttribute("class", "mood-chart-line");
    polyline.setAttribute(
      "points",
      coordinates.map(({ x, y }) => `${x.toFixed(1)},${y.toFixed(1)}`).join(" ")
    );
    svg.appendChild(polyline);
  }

  const labelIndices = [];
  if (coordinates.length === 1) {
    labelIndices.push(0);
  } else if (coordinates.length > 1) {
    labelIndices.push(0);
    const middleIndex = Math.floor((coordinates.length - 1) / 2);
    if (
      middleIndex > 0 &&
      middleIndex < coordinates.length - 1 &&
      coordinates[middleIndex].x - coordinates[0].x >= 68 &&
      coordinates[coordinates.length - 1].x - coordinates[middleIndex].x >= 68
    ) {
      labelIndices.push(middleIndex);
    }
    labelIndices.push(coordinates.length - 1);
  }

  for (const index of labelIndices) {
    const { x, point } = coordinates[index];
    const text = document.createElementNS(svgNs, "text");
    text.setAttribute("class", "mood-chart-axis-label");
    text.setAttribute("x", x.toFixed(1));
    text.setAttribute("y", String(height - 8));
    text.setAttribute(
      "text-anchor",
      index === 0 && coordinates.length > 1
        ? "start"
        : index === coordinates.length - 1 && coordinates.length > 1
          ? "end"
          : "middle"
    );
    text.textContent = formatJournalDayShort(point.journal_day);
    svg.appendChild(text);
  }

  const groups = moodGroups(coordinates);
  coordinates.forEach(({ x, y, point }, index) => {
    // Each point is a button: an invisible hit circle (up to 44px) around a small visible dot.
    const pointButton = document.createElementNS(svgNs, "g");
    pointButton.setAttribute("class", "mood-chart-point");
    pointButton.setAttribute("transform", `translate(${x.toFixed(1)} ${y.toFixed(1)})`);
    pointButton.setAttribute("tabindex", "0");
    pointButton.setAttribute("role", "button");
    pointButton.dataset.entryId = point.entry_id;
    pointButton.dataset.mood = point.mood;
    pointButton.dataset.valence = String(point.valence);
    pointButton.dataset.journalDay = point.journal_day;

    const pointLabel = `${point.title} · ${point.mood} (${formatValenceLabel(point.valence)}) · ${point.journal_day}`;
    pointButton.setAttribute("aria-label", pointLabel);

    const tooltip = document.createElementNS(svgNs, "title");
    tooltip.textContent = pointLabel;

    const hitArea = document.createElementNS(svgNs, "circle");
    hitArea.setAttribute("class", "mood-chart-hit");
    hitArea.setAttribute("r", String(MOOD_CHART_HIT_RADIUS));

    const dot = document.createElementNS(svgNs, "circle");
    dot.setAttribute("class", "mood-chart-dot");
    dot.setAttribute("r", String(MOOD_CHART_DOT_RADIUS));

    pointButton.append(tooltip, hitArea, dot);

    const group = groups[index];
    if (group.length > 1) {
      pointButton.setAttribute("aria-label", `${pointLabel} · Choose from ${group.length} Entries`);
      pointButton.setAttribute("aria-haspopup", "dialog");
    }
    const openPointEntry = () => chooseMoodEntry(group);
    pointButton.addEventListener("click", openPointEntry);
    pointButton.addEventListener("keydown", (event) => {
      if (event.key === "Enter" || event.key === " ") {
        event.preventDefault();
        openPointEntry();
      }
    });

    svg.appendChild(pointButton);
  });

  els.insightsMoodChart.replaceChildren(svg);
  // A resize redraw replaces the SVG; keep keyboard focus on the same point.
  if (focusedEntryId) {
    svg.querySelector(`.mood-chart-point[data-entry-id="${CSS.escape(focusedEntryId)}"]`)?.focus();
  }
}

// Redraw at the new width when the chart's container resizes (rotation, desktop window,
// or the Insights tab becoming visible after rendering while hidden).
if (typeof ResizeObserver !== "undefined") {
  new ResizeObserver(() => {
    const { points, renderedWidth } = state.moodChart;
    if (els.insightsMoodChart.clientWidth > 0 && points.length && moodChartWidth() !== renderedWidth) {
      renderMoodChart(points);
    }
  }).observe(els.insightsMoodChart);
}

// Tag Counts shows only the most frequent Tags by default, so a large Tag vocabulary
// doesn't push Weekly Reviews far below the fold.
const TAG_COUNTS_COLLAPSED_LIMIT = 8;
let tagCountsExpanded = false;

function applyTagCountsCollapse() {
  const items = Array.from(els.insightsTagsList.children);
  const collapsible = items.length > TAG_COUNTS_COLLAPSED_LIMIT;
  items.forEach((li, index) => {
    li.hidden = collapsible && !tagCountsExpanded && index >= TAG_COUNTS_COLLAPSED_LIMIT;
  });
  els.insightsTagsToggle.hidden = !collapsible;
  els.insightsTagsToggle.setAttribute("aria-expanded", String(collapsible && tagCountsExpanded));
  els.insightsTagsToggle.textContent = tagCountsExpanded ? "Show fewer" : `Show all ${items.length} Tags`;
}

els.insightsTagsToggle.addEventListener("click", () => {
  tagCountsExpanded = !tagCountsExpanded;
  applyTagCountsCollapse();
});

function renderFrequentTags(tags) {
  const maxCount = Math.max(1, ...tags.map((item) => item.count));
  const fragment = document.createDocumentFragment();

  for (const item of tags) {
    const li = document.createElement("li");
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "frequent-tag-button";
    btn.dataset.tag = item.tag;
    btn.dataset.count = String(item.count);

    const name = document.createElement("span");
    name.className = "frequent-tag-name";
    name.textContent = `#${item.tag}`;

    const track = document.createElement("span");
    track.className = "frequent-tag-bar-track";
    track.setAttribute("aria-hidden", "true");

    const fill = document.createElement("span");
    fill.className = "frequent-tag-bar-fill";
    fill.style.width = `${Math.max(8, Math.round((item.count / maxCount) * 100))}%`;
    track.appendChild(fill);

    const count = document.createElement("span");
    count.className = "frequent-tag-count";
    count.textContent = item.count === 1 ? "1 entry" : `${item.count} entries`;

    btn.append(name, track, count);
    btn.addEventListener("click", () => {
      archiveDates = insightsDates;
      if (month) renderCalendar();
      state.query = els.searchInput.value = "";
      state.selectedMood = "";
      renderMoodFilterBar();
      state.selectedTag = item.tag;
      renderTagFilterBar();
      closeEntryDetail();
      switchTab("entries");
      loadEntriesNow();
    });

    li.appendChild(btn);
    fragment.appendChild(li);
  }

  els.insightsTagsList.replaceChildren(fragment);
  applyTagCountsCollapse();
}

function renderInsights(data) {
  const streak = Number.isFinite(data.current_streak) ? data.current_streak : 0;
  const totalEntries = Number.isFinite(data.total_entries) ? data.total_entries : 0;
  const totalWords = Number.isFinite(data.total_words) ? data.total_words : 0;
  const points = Array.isArray(data.mood_over_time) ? data.mood_over_time : [];
  const frequentTags = Array.isArray(data.frequent_tags) ? data.frequent_tags : [];

  els.insightsStreakValue.textContent = streak === 1 ? "1 day" : `${streak} days`;
  els.insightsStreakNote.textContent = data.current_journal_day
    ? `Consecutive Journal Days · through ${data.current_journal_day}`
    : "Consecutive Journal Days";
  els.insightsTotalEntries.textContent = totalEntries.toLocaleString();
  els.insightsTotalWords.textContent = totalWords.toLocaleString();

  if (totalEntries === 0) {
    els.insightsEmpty.hidden = false;
    els.insightsMoodSection.hidden = true;
    els.insightsTagsSection.hidden = true;
    clearMoodChart();
    els.insightsTagsList.replaceChildren();
    return;
  }

  els.insightsEmpty.hidden = true;
  els.insightsMoodSection.hidden = points.length === 0;
  if (points.length > 0) {
    renderMoodChart(points);
  } else {
    clearMoodChart();
  }

  els.insightsTagsSection.hidden = frequentTags.length === 0;
  if (frequentTags.length > 0) {
    renderFrequentTags(frequentTags);
  } else {
    els.insightsTagsList.replaceChildren();
  }
}

const rangeSelect = document.getElementById("insights-range");
const customRange = document.getElementById("custom-range");
let insightsRequest = 0;
let insightsDates = null;
rangeSelect.onchange = customRange.onchange = () => {
  customRange.hidden = rangeSelect.value !== "custom";
  els.insightsBody.hidden = true;
  loadInsights();
};

async function loadInsights() {
  const request = ++insightsRequest;
  const range = rangeSelect.value;
  let start = document.getElementById("range-start").value;
  let end = document.getElementById("range-end").value;
  try {
    let query = "";
    if (range === "custom") {
      if (!start || !end) throw new Error("Choose both Journal Days.");
      if (start > end) throw new Error("The start must be on or before the end.");
      query = `?start=${start}&end=${end}`;
    } else if (range !== "all") {
      query = "?days=" + range;
    }
    const data = await apiFetch("/insights" + query);
    if (request !== insightsRequest) return;
    if (range !== "custom" && range !== "all") {
      end = data.current_journal_day;
      const first = new Date(end);
      first.setUTCDate(first.getUTCDate() + 1 - Number(range));
      start = first.toISOString().slice(0, 10);
    }
    insightsDates = range === "all" ? null : { start, end };
    state.insights = data;
    els.insightsStatus.hidden = true;
    els.insightsStatus.textContent = "";
    els.insightsBody.hidden = false;
    renderInsights(data);
  } catch (err) {
    if (request !== insightsRequest) return;
    if (!state.insights) {
      els.insightsBody.hidden = true;
    }
    els.insightsStatus.hidden = false;
    els.insightsStatus.textContent = !state.online
      ? "Laptop offline — unable to load insights."
      : err.message || "Failed to load insights.";
  }
}

function renderWeeklyReviews() {
  const { enabled, reviews, busy, error, status } = state.weeklyReviews;

  els.weeklyReviewsToggle.setAttribute("aria-checked", String(enabled));
  els.weeklyReviewsToggle.textContent = enabled ? "On" : "Off";
  els.weeklyReviewsToggle.disabled = busy;
  els.weeklyReviewsToolbar.hidden = !enabled;
  els.weeklyReviewsSyncBtn.disabled = busy;

  if (error) {
    els.weeklyReviewsError.textContent = error;
    els.weeklyReviewsError.hidden = false;
  } else {
    els.weeklyReviewsError.textContent = "";
    els.weeklyReviewsError.hidden = true;
  }

  if (status) {
    els.weeklyReviewsStatus.textContent = status;
    els.weeklyReviewsStatus.hidden = false;
  } else if (enabled && reviews.length === 0 && !busy) {
    els.weeklyReviewsStatus.textContent =
      "No completed Monday–Sunday Weekly Reviews yet. Completed weeks with Entries will appear after syncing.";
    els.weeklyReviewsStatus.hidden = false;
  } else {
    els.weeklyReviewsStatus.textContent = "";
    els.weeklyReviewsStatus.hidden = true;
  }

  els.weeklyReviewsList.textContent = "";
  els.weeklyReviewsList.hidden = !enabled || reviews.length === 0;
  if (!enabled || reviews.length === 0) {
    return;
  }

  const fragment = document.createDocumentFragment();
  for (const review of reviews) {
    const card = document.createElement("article");
    card.className = "weekly-review-card";
    card.dataset.weekStart = review.week_start;
    card.dataset.outdated = String(Boolean(review.outdated));

    const meta = document.createElement("div");
    meta.className = "weekly-review-meta";

    const range = document.createElement("span");
    range.className = "weekly-review-range";
    range.textContent = `${review.week_start} – ${review.week_end}`;
    meta.appendChild(range);

    const interpBadge = document.createElement("span");
    interpBadge.className = "interpretation-badge";
    interpBadge.textContent = review.interpretation_label || "Model interpretation";
    meta.appendChild(interpBadge);

    if (review.outdated) {
      const outdatedBadge = document.createElement("span");
      outdatedBadge.className = "outdated-badge";
      outdatedBadge.textContent = "Outdated";
      meta.appendChild(outdatedBadge);
    }

    const title = document.createElement("h3");
    title.className = "weekly-review-title";
    title.textContent = review.title;

    const source = document.createElement("p");
    source.className = "weekly-review-source";
    source.textContent =
      review.source_entry_count === 1
        ? "Based on 1 Entry"
        : `Based on ${review.source_entry_count} Entries`;

    const overview = document.createElement("p");
    overview.className = "weekly-review-overview";
    overview.textContent = review.overview;

    card.append(meta, title, source, overview);

    if (Array.isArray(review.themes) && review.themes.length > 0) {
      const themesRow = document.createElement("div");
      themesRow.className = "tag-list";
      for (const theme of review.themes) {
        const pill = document.createElement("span");
        pill.className = "tag-pill";
        pill.textContent = theme;
        themesRow.appendChild(pill);
      }
      card.appendChild(themesRow);
    }

    if (Array.isArray(review.highlights) && review.highlights.length > 0) {
      const section = document.createElement("div");
      const heading = document.createElement("h4");
      heading.className = "weekly-review-subhead";
      heading.textContent = "Highlights";
      const list = document.createElement("ul");
      list.className = "weekly-review-bullets";
      for (const item of review.highlights) {
        const li = document.createElement("li");
        li.textContent = item;
        list.appendChild(li);
      }
      section.append(heading, list);
      card.appendChild(section);
    }

    if (Array.isArray(review.open_threads) && review.open_threads.length > 0) {
      const section = document.createElement("div");
      const heading = document.createElement("h4");
      heading.className = "weekly-review-subhead";
      heading.textContent = "Open Threads";
      const list = document.createElement("ul");
      list.className = "weekly-review-bullets";
      for (const item of review.open_threads) {
        const li = document.createElement("li");
        li.textContent = item;
        list.appendChild(li);
      }
      section.append(heading, list);
      card.appendChild(section);
    }

    const actions = document.createElement("div");
    actions.className = "weekly-review-actions";

    const regenBtn = document.createElement("button");
    regenBtn.type = "button";
    regenBtn.className = "btn-secondary";
    regenBtn.dataset.action = "regenerate";
    regenBtn.textContent = "Regenerate";
    regenBtn.disabled = busy;

    const deleteBtn = document.createElement("button");
    deleteBtn.type = "button";
    deleteBtn.className = "btn-danger-ghost";
    deleteBtn.dataset.action = "delete";
    deleteBtn.textContent = "Delete";
    deleteBtn.disabled = busy;

    actions.append(regenBtn, deleteBtn);

    const pending = state.weeklyReviews.pendingConfirm;
    const regenConfirmOpen =
      !busy && pending?.weekStart === review.week_start && pending?.action === "regenerate";
    const deleteConfirmOpen =
      !busy && pending?.weekStart === review.week_start && pending?.action === "delete";

    const regenConfirm = document.createElement("div");
    regenConfirm.className = "confirm-bar";
    regenConfirm.dataset.confirm = "regenerate";
    regenConfirm.setAttribute("role", "alert");
    regenConfirm.hidden = !regenConfirmOpen;
    const regenCopy = document.createElement("span");
    regenCopy.className = "confirm-bar-copy";
    regenCopy.textContent = "Replace this Weekly Review with a fresh model interpretation?";
    const regenConfirmActions = document.createElement("div");
    regenConfirmActions.className = "confirm-bar-actions";
    const confirmRegenBtn = document.createElement("button");
    confirmRegenBtn.type = "button";
    confirmRegenBtn.className = "btn-primary";
    confirmRegenBtn.dataset.confirmAction = "regenerate";
    confirmRegenBtn.textContent = "Confirm regenerate";
    const cancelRegenBtn = document.createElement("button");
    cancelRegenBtn.type = "button";
    cancelRegenBtn.className = "btn-secondary";
    cancelRegenBtn.textContent = "Cancel";
    regenConfirmActions.append(confirmRegenBtn, cancelRegenBtn);
    regenConfirm.append(regenCopy, regenConfirmActions);

    const deleteConfirm = document.createElement("div");
    deleteConfirm.className = "confirm-bar is-danger";
    deleteConfirm.dataset.confirm = "delete";
    deleteConfirm.setAttribute("role", "alert");
    deleteConfirm.hidden = !deleteConfirmOpen;
    const deleteCopy = document.createElement("span");
    deleteCopy.className = "confirm-bar-copy";
    deleteCopy.textContent = "Move this Weekly Review to trash?";
    const deleteConfirmActions = document.createElement("div");
    deleteConfirmActions.className = "confirm-bar-actions";
    const confirmDeleteBtn = document.createElement("button");
    confirmDeleteBtn.type = "button";
    confirmDeleteBtn.className = "btn-danger";
    confirmDeleteBtn.dataset.confirmAction = "delete";
    confirmDeleteBtn.textContent = "Confirm delete";
    const cancelDeleteBtn = document.createElement("button");
    cancelDeleteBtn.type = "button";
    cancelDeleteBtn.className = "btn-secondary";
    cancelDeleteBtn.textContent = "Cancel";
    deleteConfirmActions.append(confirmDeleteBtn, cancelDeleteBtn);
    deleteConfirm.append(deleteCopy, deleteConfirmActions);

    regenBtn.addEventListener("click", () => {
      state.weeklyReviews.pendingConfirm = {
        weekStart: review.week_start,
        action: "regenerate",
      };
      deleteConfirm.hidden = true;
      regenConfirm.hidden = false;
    });
    cancelRegenBtn.addEventListener("click", () => {
      state.weeklyReviews.pendingConfirm = null;
      regenConfirm.hidden = true;
    });
    confirmRegenBtn.addEventListener("click", () => {
      state.weeklyReviews.pendingConfirm = null;
      regenerateWeeklyReview(review.week_start);
    });

    deleteBtn.addEventListener("click", () => {
      state.weeklyReviews.pendingConfirm = {
        weekStart: review.week_start,
        action: "delete",
      };
      regenConfirm.hidden = true;
      deleteConfirm.hidden = false;
    });
    cancelDeleteBtn.addEventListener("click", () => {
      state.weeklyReviews.pendingConfirm = null;
      deleteConfirm.hidden = true;
    });
    confirmDeleteBtn.addEventListener("click", () => {
      state.weeklyReviews.pendingConfirm = null;
      deleteWeeklyReview(review.week_start);
    });

    card.append(actions, regenConfirm, deleteConfirm);
    fragment.appendChild(card);
  }

  els.weeklyReviewsList.appendChild(fragment);
}

async function loadWeeklyReviews() {
  try {
    const data = await apiFetch("/weekly-reviews");
    state.weeklyReviews.enabled = Boolean(data.enabled);
    state.weeklyReviews.reviews = Array.isArray(data.reviews) ? data.reviews : [];
    state.weeklyReviews.error = "";
    renderWeeklyReviews();
  } catch (err) {
    state.weeklyReviews.error = !state.online
      ? "Laptop offline — unable to load Weekly Reviews."
      : err.message || "Failed to load Weekly Reviews.";
    renderWeeklyReviews();
  }
}

async function toggleWeeklyReviews() {
  if (state.weeklyReviews.busy) return;
  const nextEnabled = !state.weeklyReviews.enabled;
  state.weeklyReviews.busy = true;
  state.weeklyReviews.error = "";
  state.weeklyReviews.status = nextEnabled
    ? "Enabling Weekly Reviews…"
    : "Disabling Weekly Reviews…";
  renderWeeklyReviews();

  try {
    const updated = await apiFetch("/weekly-reviews/settings", {
      method: "PUT",
      body: JSON.stringify({ enabled: nextEnabled }),
    });
    state.weeklyReviews.enabled = Boolean(updated.enabled);
    state.weeklyReviews.busy = false;
    if (state.weeklyReviews.enabled) {
      await syncWeeklyReviews();
    } else {
      state.weeklyReviews.reviews = [];
      state.weeklyReviews.status = "Weekly Reviews disabled.";
      renderWeeklyReviews();
    }
  } catch (err) {
    state.weeklyReviews.busy = false;
    state.weeklyReviews.status = "";
    state.weeklyReviews.error = err.message || "Could not update Weekly Reviews setting.";
    renderWeeklyReviews();
  }
}

async function syncWeeklyReviews() {
  if (state.weeklyReviews.busy) return;
  state.weeklyReviews.busy = true;
  state.weeklyReviews.error = "";
  state.weeklyReviews.status = "Syncing completed weeks…";
  renderWeeklyReviews();

  try {
    const result = await apiFetch("/weekly-reviews/sync", { method: "POST" });
    state.weeklyReviews.enabled = Boolean(result.enabled);
    state.weeklyReviews.reviews = Array.isArray(result.reviews) ? result.reviews : [];
    state.weeklyReviews.error = result.error || "";
    const generated = Array.isArray(result.generated_weeks)
      ? result.generated_weeks.length
      : 0;
    if (generated > 0) {
      state.weeklyReviews.status =
        generated === 1
          ? "Generated 1 Weekly Review."
          : `Generated ${generated} Weekly Reviews.`;
    } else if (!result.error && state.weeklyReviews.reviews.length > 0) {
      state.weeklyReviews.status = "Weekly Reviews are up to date.";
    } else {
      state.weeklyReviews.status = "";
    }
  } catch (err) {
    state.weeklyReviews.status = "";
    state.weeklyReviews.error = err.message || "Could not sync Weekly Reviews.";
  } finally {
    state.weeklyReviews.busy = false;
    renderWeeklyReviews();
  }
}

async function regenerateWeeklyReview(weekStart) {
  if (state.weeklyReviews.busy) return;
  state.weeklyReviews.busy = true;
  state.weeklyReviews.error = "";
  state.weeklyReviews.status = `Regenerating Weekly Review for ${weekStart}…`;
  renderWeeklyReviews();

  try {
    const updated = await apiFetch(`/weekly-reviews/${weekStart}/regenerate`, {
      method: "POST",
      body: JSON.stringify({ confirmed: true }),
    });
    state.weeklyReviews.reviews = state.weeklyReviews.reviews.map((item) =>
      item.week_start === weekStart ? updated : item
    );
    state.weeklyReviews.status = `Regenerated Weekly Review for ${weekStart}.`;
  } catch (err) {
    state.weeklyReviews.status = "";
    state.weeklyReviews.error = err.message || "Could not regenerate Weekly Review.";
  } finally {
    state.weeklyReviews.busy = false;
    renderWeeklyReviews();
  }
}

async function deleteWeeklyReview(weekStart) {
  if (state.weeklyReviews.busy) return;
  state.weeklyReviews.busy = true;
  state.weeklyReviews.error = "";
  state.weeklyReviews.status = `Deleting Weekly Review for ${weekStart}…`;
  renderWeeklyReviews();

  try {
    await apiFetch(`/weekly-reviews/${weekStart}`, { method: "DELETE" });
    state.weeklyReviews.reviews = state.weeklyReviews.reviews.filter(
      (item) => item.week_start !== weekStart
    );
    state.weeklyReviews.status = `Moved Weekly Review for ${weekStart} to trash.`;
  } catch (err) {
    state.weeklyReviews.status = "";
    state.weeklyReviews.error = err.message || "Could not delete Weekly Review.";
  } finally {
    state.weeklyReviews.busy = false;
    renderWeeklyReviews();
  }
}

// Sidecar status vocabulary shared with the Laptop Admin UI: "Ready", "Degraded",
// "Unavailable" (a sidecar is down) and "Offline" (the laptop server is unreachable).
// `data-status` drives the semantic colour.
const STATUS_LABELS = {
  ready: "Ready",
  degraded: "Degraded",
  unavailable: "Unavailable",
  offline: "Offline",
};

function setStatus(el, status) {
  const key = STATUS_LABELS[status] ? status : "degraded";
  el.dataset.status = key;
  el.textContent = STATUS_LABELS[key];
}

async function loadHealth() {
  try {
    const health = await apiFetch("/health");
    state.health = health;
    setStatus(els.healthOverall, health.status);
    setStatus(els.healthTranscription, health.transcription?.ready ? "ready" : "unavailable");
    setStatus(els.healthProcessing, health.processing?.ready ? "ready" : "unavailable");
    updateRecordReadiness();
  } catch {
    state.health = null;
    for (const el of [els.healthOverall, els.healthTranscription, els.healthProcessing]) {
      setStatus(el, "offline");
    }
    updateRecordReadiness();
  }
}

function updateRecordReadiness() {
  if (!state.online || !state.health) {
    els.recordReadinessCopy.textContent =
      "Laptop server is offline. Recording requires a live connection to your laptop.";
    els.recordToggleBtn.disabled = !state.recording.active;
    return;
  }

  const sttReady = Boolean(state.health.transcription?.ready);
  const llmReady = Boolean(state.health.processing?.ready);

  if (sttReady && llmReady) {
    els.recordReadinessCopy.textContent =
      "Transcription and Draft processing are ready.";
    els.recordToggleBtn.disabled = state.recording.busy;
  } else if (sttReady && !llmReady) {
    els.recordReadinessCopy.textContent =
      "Transcription is ready. Draft processing is currently unavailable — you can still record and transcribe, then retry processing once the LLM sidecar returns.";
    els.recordToggleBtn.disabled = state.recording.busy;
  } else {
    els.recordReadinessCopy.textContent =
      "Transcription sidecar is unavailable. Start whisper-server on your laptop to record.";
    els.recordToggleBtn.disabled = !state.recording.active;
  }
}

async function loadPrompts() {
  try {
    state.prompts = await apiFetch("/prompts");
    state.promptsStatus = "ready";
  } catch {
    // Drop any earlier list so a stale Prompt is never attached while none is shown.
    state.prompts = [];
    state.promptsStatus = "unavailable";
  }
  renderCurrentPrompt();
}

function hasUsablePrompts() {
  return state.promptsStatus === "ready" && state.prompts.length > 0;
}

function getSelectedPrompt() {
  if (!state.usePrompt || !hasUsablePrompts()) {
    return null;
  }
  return state.prompts[state.promptIndex % state.prompts.length];
}

const PROMPT_STATUS_COPY = {
  loading: "Loading prompts…",
  unavailable: "Prompts unavailable while laptop is offline.",
};

function renderCurrentPrompt() {
  els.togglePromptBtn.setAttribute("aria-pressed", String(state.usePrompt));
  els.togglePromptBtn.textContent = state.usePrompt ? "Using prompt" : "No prompt";
  els.nextPromptBtn.disabled = !state.usePrompt || !hasUsablePrompts();

  if (!state.usePrompt) {
    els.promptPreview.textContent = "Freeform reflection (no prompt attached).";
    els.promptPreview.classList.add("is-muted");
    return;
  }

  els.promptPreview.classList.remove("is-muted");
  if (state.promptsStatus !== "ready") {
    els.promptPreview.textContent = PROMPT_STATUS_COPY[state.promptsStatus];
    return;
  }
  if (!state.prompts.length) {
    els.promptPreview.textContent = "No prompts available.";
    return;
  }
  els.promptPreview.textContent =
    state.prompts[state.promptIndex % state.prompts.length];
}

function formatElapsed(seconds) {
  const clamped = Math.max(0, Math.floor(seconds));
  const mins = String(Math.floor(clamped / 60)).padStart(2, "0");
  const secs = String(clamped % 60).padStart(2, "0");
  return `${mins}:${secs}`;
}

function pickRecordingMimeType() {
  if (typeof MediaRecorder === "undefined" || !MediaRecorder.isTypeSupported) {
    return "";
  }
  const candidates = [
    "audio/mp4",
    "audio/webm;codecs=opus",
    "audio/webm",
    "audio/ogg;codecs=opus",
  ];
  return candidates.find((type) => MediaRecorder.isTypeSupported(type)) || "";
}

function extensionForMime(mime) {
  if (!mime) return "webm";
  if (mime.includes("mp4")) return "m4a";
  if (mime.includes("ogg")) return "ogg";
  if (mime.includes("wav")) return "wav";
  return "webm";
}

function stopMediaTracks(stream) {
  if (!stream) return;
  for (const track of stream.getTracks()) {
    try {
      track.stop();
    } catch {
      // ignore
    }
  }
}

function resetRecorderUi() {
  if (state.recording.timerId) {
    clearInterval(state.recording.timerId);
    state.recording.timerId = null;
  }
  state.recording.active = false;
  state.recording.busy = false;
  state.recording.mediaRecorder = null;
  state.recording.chunks = [];
  stopMediaTracks(state.recording.stream);
  state.recording.stream = null;

  els.recordToggleBtn.classList.remove("is-recording");
  els.recordToggleLabel.textContent = "Start recording";
  els.recordTimer.textContent = "00:00";
  updateRecordReadiness();
}

function showRecordError(message) {
  els.recordError.textContent = message;
  els.recordError.hidden = false;
}

function clearRecordError() {
  els.recordError.textContent = "";
  els.recordError.hidden = true;
}

function resetDraftSession() {
  state.draftSession = null;
  els.draftReviewForm.reset();
  setDraftProcessing(false);
  els.saveDraftBtn.disabled = false;
  els.draftTranscript.textContent = "";
  els.recoveryTranscript.textContent = "";
  els.draftPromptBadge.textContent = "";
  els.restoreDraftBtn.hidden = true;
  els.returnDraftBtn.hidden = true;
  els.transcriptRecoveryCard.hidden = true;
  els.draftReviewCard.hidden = true;
  els.recorderCard.hidden = false;
  els.recordPromptCard.hidden = false;
  els.draftError.hidden = true;
  clearRecordError();
  els.recordStatus.textContent =
    "Recordings are transient and discarded immediately after transcription.";
  resetRecorderUi();
}

async function startRecording() {
  clearRecordError();
  if (!navigator.mediaDevices || !navigator.mediaDevices.getUserMedia) {
    showRecordError("Microphone capture is not supported in this browser.");
    return;
  }

  try {
    const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
    const mimeType = pickRecordingMimeType();
    const recorder = mimeType
      ? new MediaRecorder(stream, { mimeType })
      : new MediaRecorder(stream);

    state.recording.stream = stream;
    state.recording.mediaRecorder = recorder;
    state.recording.chunks = [];
    state.recording.active = true;
    state.recording.startedAt = Date.now();

    recorder.addEventListener("dataavailable", (event) => {
      if (event.data && event.data.size > 0) {
        state.recording.chunks.push(event.data);
      }
    });

    recorder.addEventListener("stop", async () => {
      const chunks = state.recording.chunks;
      const actualMime = recorder.mimeType || mimeType || "audio/webm";
      state.recording.chunks = [];
      stopMediaTracks(state.recording.stream);
      state.recording.stream = null;
      if (state.recording.timerId) {
        clearInterval(state.recording.timerId);
        state.recording.timerId = null;
      }
      state.recording.active = false;
      els.recordToggleBtn.classList.remove("is-recording");
      els.recordToggleLabel.textContent = "Start recording";

      let transientBlob = new Blob(chunks, { type: actualMime });
      await handleCompletedRecording(transientBlob, actualMime);
      transientBlob = null;
    });

    recorder.start();
    els.recordToggleBtn.classList.add("is-recording");
    els.recordToggleLabel.textContent = "Stop recording";
    els.recordStatus.textContent = "Recording… tap Stop when you finish speaking.";
    els.recordTimer.textContent = "00:00";

    state.recording.timerId = setInterval(() => {
      const elapsed = (Date.now() - state.recording.startedAt) / 1000;
      els.recordTimer.textContent = formatElapsed(elapsed);
      if (elapsed >= MAX_RECORDING_SECONDS && state.recording.active) {
        stopRecording();
      }
    }, 250);
  } catch (err) {
    resetRecorderUi();
    showRecordError(
      err?.message || "Could not access the microphone. Check browser permissions."
    );
  }
}

function stopRecording() {
  const recorder = state.recording.mediaRecorder;
  if (recorder && recorder.state !== "inactive") {
    recorder.stop();
  }
}

async function handleCompletedRecording(blob, mimeType) {
  state.recording.busy = true;
  els.recordToggleBtn.disabled = true;
  els.recordStatus.textContent = "Transcribing your recording…";
  clearRecordError();

  const prompt = getSelectedPrompt();
  const ext = extensionForMime(mimeType);
  const form = new FormData();
  form.append("audio", blob, `recording.${ext}`);

  try {
    const result = await apiFetch("/transcribe", {
      method: "POST",
      body: form,
    });
    state.draftSession = {
      transcript: result.transcript,
      audioDurationSeconds: result.audio_duration_seconds,
      prompt,
      draft: null,
      versions: [],
    };
    state.recording.busy = false;
    await processCurrentTranscript();
  } catch (err) {
    state.recording.busy = false;
    els.recordStatus.textContent =
      "Recordings are transient and discarded immediately after transcription.";
    showRecordError(err.message || "Transcription failed. Please try again.");
    updateRecordReadiness();
  }
}

function draftFields() {
  return Object.fromEntries(new FormData(els.draftReviewForm));
}

function hasDraftEdits(session) {
  const fields = draftFields();
  return Object.keys(fields).some(key => fields[key] !== session.original[key]);
}

function setDraftProcessing(busy) {
  els.draftReviewForm.inert = busy;
  els.returnDraftBtn.disabled = busy;
  els.restoreDraftBtn.disabled = busy;
  els.reprocessDraftBtn.textContent = busy ? "Processing…" : "Re-process";
  els.retryProcessBtn.disabled = busy;
  els.reprocessDraftBtn.disabled = busy;
}

async function processCurrentTranscript() {
  const session = state.draftSession;
  if (!session) return;
  setDraftProcessing(true);
  els.recordStatus.textContent = "Drafting your entry…";
  els.draftError.hidden = true;
  clearRecordError();

  const payload = {
    transcript: state.draftSession.transcript,
    existing_tags: state.tags,
  };
  if (state.draftSession.prompt) {
    payload.prompt = state.draftSession.prompt;
  }

  try {
    const draft = await apiFetch("/process", {
      method: "POST",
      body: JSON.stringify(payload),
    });
    if (state.draftSession !== session) return;
    if (session.draft && hasDraftEdits(session)) session.versions.push(draftFields());
    session.draft = draft;
    renderDraftReview();
  } catch (err) {
    if (state.draftSession !== session) return;
    renderTranscriptRecovery(
      err.message || "Draft processing failed. Your transcript is preserved below."
    );
  } finally {
    if (state.draftSession === session) setDraftProcessing(false);
  }
}

function renderTranscriptRecovery(errorMessage) {
  if (!state.draftSession) return;
  els.recorderCard.hidden = true;
  els.recordPromptCard.hidden = true;
  els.draftReviewCard.hidden = true;
  els.transcriptRecoveryCard.hidden = false;
  els.returnDraftBtn.hidden = !state.draftSession.draft;
  els.processErrorCopy.textContent = errorMessage;
  els.recoveryTranscript.textContent = state.draftSession.transcript;
}

function renderDraftReview() {
  if (!state.draftSession || !state.draftSession.draft) return;
  const { draft, transcript, prompt } = state.draftSession;

  els.recorderCard.hidden = true;
  els.recordPromptCard.hidden = true;
  els.transcriptRecoveryCard.hidden = true;
  els.draftReviewCard.hidden = false;
  els.draftError.hidden = true;

  if (prompt) {
    els.draftPromptBadge.textContent = `Prompt: ${prompt}`;
    els.draftPromptBadge.hidden = false;
  } else {
    els.draftPromptBadge.hidden = true;
  }

  els.draftTitle.value = draft.title;
  els.draftMood.value = draft.mood;
  els.draftTags.value = (draft.tags || []).join(", ");
  els.draftSummary.value = draft.summary;
  els.draftActionItems.value = (draft.action_items || []).join("\n");
  els.draftTranscript.textContent = transcript;
  state.draftSession.original = draftFields();
  els.restoreDraftBtn.hidden = !state.draftSession.versions.length;
}

async function submitDraftForm(event) {
  event.preventDefault();
  if (!state.draftSession) return;
  els.draftError.hidden = true;
  const session = state.draftSession;
  const selection = detailRequest;
  els.saveDraftBtn.disabled = true;
  els.reprocessDraftBtn.disabled = true;

  const tags = els.draftTags.value
    .split(",")
    .map((t) => t.trim())
    .filter(Boolean);
  const actionItems = els.draftActionItems.value
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean);

  const payload = {
    title: els.draftTitle.value.trim(),
    summary: els.draftSummary.value.trim(),
    mood: els.draftMood.value,
    tags,
    action_items: actionItems,
    raw_transcript: state.draftSession.transcript,
    audio_duration_seconds: state.draftSession.audioDurationSeconds,
  };
  if (state.draftSession.prompt) {
    payload.prompt = state.draftSession.prompt;
  }

  try {
    const saved = await apiFetch("/entries", {
      method: "POST",
      body: JSON.stringify(payload),
    });
    if (state.draftSession !== session) return;
    resetDraftSession();
    await refreshJournal();
    if (state.activeTab !== "record" || detailRequest !== selection || state.draftSession) return;
    switchTab("entries");
    await openEntryDetail(saved.id);
  } catch (err) {
    if (state.draftSession !== session) return;
    els.draftError.textContent = err.message || "Could not save Entry.";
    els.draftError.hidden = false;
  } finally {
    if (state.draftSession === session) {
      els.saveDraftBtn.disabled = false;
      els.reprocessDraftBtn.disabled = false;
    }
  }
}

// Clear edit inputs so one Entry's derived fields can never carry over into another
// Entry's edit form; enterEditMode() repopulates them from the active Entry.
function clearEditForm() {
  els.detailEditForm.reset();
  els.compareHeading.hidden = true;
  els.saveEditBtn.textContent = "Save changes";
  els.cancelEditBtn.textContent = "Cancel";
  els.detailEditForm.inert = false;
}

function renderEntryDetail(entry) {
  state.activeEntry = entry;
  state.editing = false;
  clearEditForm();

  els.archiveView.hidden = true;
  els.detailView.hidden = false;
  els.detailReadMode.hidden = false;
  els.detailEditForm.hidden = true;
  els.detailReadActions.hidden = false;
  els.deleteConfirmBar.hidden = true;
  els.detailError.hidden = true;
  els.detailTranscriptDetails.open = false;

  els.detailJournalDay.textContent = entry.journal_day;
  els.detailMood.textContent = entry.mood;
  els.detailEdited.hidden = !entry.edited_at;
  els.detailTitle.textContent = entry.title;

  if (entry.prompt) {
    els.detailPrompt.textContent = `Prompt: ${entry.prompt}`;
    els.detailPrompt.hidden = false;
  } else {
    els.detailPrompt.hidden = true;
  }

  els.detailTags.textContent = "";
  for (const tag of entry.tags || []) {
    const span = document.createElement("span");
    span.className = "tag-pill";
    span.textContent = `#${tag}`;
    els.detailTags.appendChild(span);
  }

  els.detailSummary.textContent = entry.summary;

  els.detailActionItems.textContent = "";
  if (entry.action_items && entry.action_items.length) {
    for (const item of entry.action_items) {
      const li = document.createElement("li");
      li.textContent = item;
      els.detailActionItems.appendChild(li);
    }
    els.detailActionItemsSection.hidden = false;
  } else {
    els.detailActionItemsSection.hidden = true;
  }

  els.detailTranscript.textContent = entry.raw_transcript;
}

let detailRequest;
let detailOrigin = "entries";

async function openEntryDetail(entryId, origin = "entries") {
  closeEntryDetail(false);
  const request = new AbortController();
  detailRequest = request;
  try {
    const entry = await apiFetch(`/entries/${entryId}`, { signal: request.signal });
    if (request.signal.aborted) return;
    detailOrigin = origin;
    els.detailBackBtn.textContent = origin === "insights" ? "← Back to Insights" : "← Back to Entries";
    renderEntryDetail(entry);
  } catch (err) {
    if (!request.signal.aborted) els.entriesStatus.textContent = err.message || "Could not load entry.";
  }
}

function closeEntryDetail(returnToOrigin = true) {
  detailRequest?.abort();
  cancelProcessing();
  state.activeEntry = null;
  state.editing = false;
  clearEditForm();
  els.detailView.hidden = true;
  els.archiveView.hidden = false;
  if (returnToOrigin && detailOrigin === "insights") switchTab("insights");
  detailOrigin = "entries";
}

let processingRequest;

function cancelProcessing() {
  processingRequest?.abort();
  processingRequest = null;
  els.detailProcessing.hidden = true;
  els.detailReadActions.hidden = false;
}

async function reprocessEntry() {
  const entry = state.activeEntry;
  if (!entry || processingRequest) return;
  const request = new AbortController();
  processingRequest = request;
  els.detailReadActions.hidden = true;
  els.detailError.hidden = true;
  els.deleteConfirmBar.hidden = true;
  els.detailProcessing.hidden = false;
  try {
    const draft = await apiFetch(`/entries/${entry.id}/reprocess`, {
      method: "POST", signal: request.signal,
    });
    if (request.signal.aborted) return;
    cancelProcessing();
    enterEditMode(draft);
    els.editTitle.focus();
  } catch (err) {
    if (request.signal.aborted) return;
    cancelProcessing();
    els.detailError.textContent = err.message || "Processing failed. Try Re-process again.";
    els.detailError.hidden = false;
  }
}

function enterEditMode(draft = null) {
  if (!state.activeEntry) return;
  state.editing = true;
  els.detailError.hidden = true;
  els.deleteConfirmBar.hidden = true;
  els.detailReadMode.hidden = !draft;
  els.detailReadActions.hidden = true;
  els.detailEditForm.hidden = false;
  if (draft) {
    els.compareHeading.hidden = false;
    els.saveEditBtn.textContent = "Apply Draft";
    els.cancelEditBtn.textContent = "Discard Draft";
  }
  const fields = draft || state.activeEntry;
  els.editTitle.value = fields.title;
  els.editMood.value = fields.mood;
  els.editTags.value = (fields.tags || []).join(", ");
  els.editSummary.value = fields.summary;
  els.editActionItems.value = (fields.action_items || []).join("\n");
}

function cancelEditMode() {
  if (!state.activeEntry) return;
  renderEntryDetail(state.activeEntry);
}

async function submitEditForm(event) {
  event.preventDefault();
  if (!state.activeEntry) return;
  els.detailError.hidden = true;

  const tags = els.editTags.value
    .split(",")
    .map((t) => t.trim())
    .filter(Boolean);
  const actionItems = els.editActionItems.value
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean);

  const payload = {
    title: els.editTitle.value.trim(),
    mood: els.editMood.value,
    tags,
    summary: els.editSummary.value.trim(),
    action_items: actionItems,
  };

  const entry = state.activeEntry;
  els.detailEditForm.inert = true;
  try {
    const updated = await apiFetch(`/entries/${entry.id}`, {
      method: "PATCH",
      body: JSON.stringify(payload),
    });
    if (state.activeEntry === entry) renderEntryDetail(updated);
    await refreshJournal();
  } catch (err) {
    if (state.activeEntry !== entry) return;
    els.detailEditForm.inert = false;
    els.detailError.textContent = err.message || "Could not save changes.";
    els.detailError.hidden = false;
  }
}

async function confirmDeleteEntry() {
  const entry = state.activeEntry;
  if (!entry) return;
  els.detailError.hidden = true;
  try {
    await apiFetch(`/entries/${entry.id}`, { method: "DELETE" });
    if (state.activeEntry === entry) closeEntryDetail();
    await refreshJournal();
  } catch (err) {
    if (state.activeEntry !== entry) return;
    els.detailError.textContent = err.message || "Could not delete entry.";
    els.detailError.hidden = false;
  }
}

function switchTab(tabName) {
  if (tabName !== "entries") detailRequest?.abort();
  state.activeTab = tabName;
  for (const btn of els.tabButtons) {
    const active = btn.dataset.tab === tabName;
    btn.classList.toggle("is-active", active);
    if (active) {
      btn.setAttribute("aria-current", "page");
    } else {
      btn.removeAttribute("aria-current");
    }
  }
  for (const panel of els.tabPanels) {
    panel.hidden = panel.dataset.tabPanel !== tabName;
  }
  if (tabName === "settings" || tabName === "record") {
    loadHealth();
    if (tabName === "settings" && state.auth.authenticated) {
      checkVaultStatus();
    }
  } else if (tabName === "insights") {
    loadInsights();
    loadWeeklyReviews();
  }
}

function bindEvents() {
  for (const btn of els.tabButtons) {
    btn.addEventListener("click", () => switchTab(btn.dataset.tab));
  }

  els.searchInput.addEventListener("input", () => {
    state.query = els.searchInput.value;
    updateClearFiltersVisibility();
    clearTimeout(state.searchDebounceTimer);
    state.searchDebounceTimer = setTimeout(() => loadEntries(), 120);
  });

  els.clearFiltersBtn.addEventListener("click", () => {
    state.selectedMood = "";
    state.selectedTag = "";
    archiveDates = null;
    if (month) renderCalendar();
    els.searchInput.value = "";
    renderMoodFilterBar();
    renderTagFilterBar();
    loadEntriesNow();
  });

  els.detailBackBtn.addEventListener("click", () => closeEntryDetail());
  els.detailEditBtn.addEventListener("click", () => enterEditMode());
  document.getElementById("detail-reprocess-btn").addEventListener("click", reprocessEntry);
  document.getElementById("cancel-processing-btn").addEventListener("click", cancelProcessing);
  els.cancelEditBtn.addEventListener("click", cancelEditMode);
  els.detailEditForm.addEventListener("submit", submitEditForm);

  els.detailDeleteBtn.addEventListener("click", () => {
    els.deleteConfirmBar.hidden = false;
  });
  els.cancelDeleteBtn.addEventListener("click", () => {
    els.deleteConfirmBar.hidden = true;
  });
  els.confirmDeleteBtn.addEventListener("click", confirmDeleteEntry);

  els.togglePromptBtn.addEventListener("click", () => {
    state.usePrompt = !state.usePrompt;
    renderCurrentPrompt();
  });
  els.nextPromptBtn.addEventListener("click", () => {
    state.promptIndex += 1;
    renderCurrentPrompt();
  });

  els.recordToggleBtn.addEventListener("click", () => {
    if (state.recording.active) {
      stopRecording();
    } else {
      startRecording();
    }
  });
  els.retryProcessBtn.addEventListener("click", () => {
    processCurrentTranscript();
  });
  els.discardTranscriptBtn.addEventListener("click", resetDraftSession);
  els.returnDraftBtn.addEventListener("click", () => {
    els.transcriptRecoveryCard.hidden = true;
    els.draftReviewCard.hidden = false;
  });
  els.restoreDraftBtn.addEventListener("click", () => {
    const session = state.draftSession;
    if (hasDraftEdits(session) && !confirm("Replace your current edits with the previous Draft?")) return;
    for (const [name, value] of Object.entries(session.versions.pop())) {
      els.draftReviewForm.elements.namedItem(name).value = value;
    }
    els.restoreDraftBtn.hidden = !session.versions.length;
  });
  els.reprocessDraftBtn.addEventListener("click", () => {
    if (hasDraftEdits(state.draftSession) &&
        !confirm("Replace your edits with a new Draft? You can restore them before saving.")) return;
    processCurrentTranscript();
  });
  els.discardDraftBtn.addEventListener("click", resetDraftSession);
  els.draftReviewForm.addEventListener("submit", submitDraftForm);

  els.offlineRetryBtn.addEventListener("click", refreshAll);

  if (els.weeklyReviewsToggle) {
    els.weeklyReviewsToggle.addEventListener("click", toggleWeeklyReviews);
  }
  if (els.weeklyReviewsSyncBtn) {
    els.weeklyReviewsSyncBtn.addEventListener("click", syncWeeklyReviews);
  }

  if (els.serverUrlForm) {
    els.serverUrlForm.addEventListener("submit", handleServerUrlSubmit);
  }
  if (els.resetServerUrlBtn) {
    els.resetServerUrlBtn.addEventListener("click", handleServerUrlReset);
  }

  if (els.pairingForm) {
    els.pairingForm.addEventListener("submit", (event) => {
      event.preventDefault();
      completePairing(
        els.pairingTokenInput?.value,
        els.pairingLabelInput?.value
      );
    });
  }
  if (els.authRecheckBtn) {
    els.authRecheckBtn.addEventListener("click", async () => {
      const ok = await checkAuthSession();
      if (ok) {
        refreshAll();
      }
    });
  }
  if (els.vaultUnlockForm) {
    els.vaultUnlockForm.addEventListener("submit", (event) => {
      event.preventDefault();
      submitVaultUnlock(els.vaultPassphraseInput?.value);
    });
  }
  if (els.pwaLockJournalBtn) {
    els.pwaLockJournalBtn.addEventListener("click", lockJournalFromPwa);
  }

  window.addEventListener("offline", () => setOnlineStatus(false));
  window.addEventListener("online", refreshAll);
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "visible" && state.auth.authenticated && !state.vault.locked) {
      refreshJournal();
    }
  });
}

async function refreshAll() {
  await loadHealth();
  if (!state.auth.authenticated) {
    const ok = await checkAuthSession();
    if (!ok) return;
  }
  const unlocked = await checkVaultStatus();
  if (!unlocked) return;
  await Promise.all([refreshJournal(), loadPrompts()]);
}

async function bootstrapAuthAndLoad() {
  const params = new URLSearchParams(window.location.search);
  const pairToken = params.get("pair");
  if (pairToken) {
    params.delete("pair");
    const nextSearch = params.toString();
    const cleanUrl = `${window.location.pathname}${nextSearch ? `?${nextSearch}` : ""}${window.location.hash}`;
    window.history.replaceState({}, document.title, cleanUrl);
    showAuthGate({
      revoked: false,
      statusMessage: "Completing pairing…",
    });
    await completePairing(pairToken, "");
    return;
  }

  const authenticated = await checkAuthSession();
  if (authenticated) {
    await refreshAll();
  } else {
    await loadHealth();
  }
}

function init() {
  loadServerUrlOverride();
  renderServerUrlSettings();
  renderMoodFilterBar();
  bindEvents();
  bootstrapAuthAndLoad();
  // Lightweight reachability check so shutting down the laptop surfaces the offline banner promptly.
  setInterval(() => {
    loadHealth();
  }, 5000);
}

init();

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

const state = {
  activeTab: "entries",
  online: true,
  health: null,
  query: "",
  selectedMood: "",
  selectedTag: "",
  entries: [],
  tags: [],
  prompts: [],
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
};

const els = {
  connectionDot: document.getElementById("connection-dot"),
  connectionLabel: document.getElementById("connection-label"),
  offlineBanner: document.getElementById("offline-banner"),
  offlineRetryBtn: document.getElementById("offline-retry-btn"),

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

  healthOverall: document.getElementById("health-overall"),
  healthTranscription: document.getElementById("health-transcription"),
  healthProcessing: document.getElementById("health-processing"),
};

function setOnlineStatus(isOnline) {
  const wasOffline = !state.online;
  state.online = isOnline;
  els.offlineBanner.hidden = isOnline;
  els.connectionDot.classList.toggle("is-online", isOnline);
  els.connectionDot.classList.toggle("is-offline", !isOnline);
  els.connectionLabel.textContent = isOnline ? "Laptop online" : "Laptop offline";
  if (wasOffline && isOnline) {
    loadEntries();
    loadTags();
    loadPrompts();
  }
}

async function apiFetch(path, options = {}) {
  try {
    const isFormData =
      typeof FormData !== "undefined" && options.body instanceof FormData;
    const response = await fetch(path, {
      cache: "no-store",
      ...options,
      headers: {
        ...(options.body && !isFormData
          ? { "Content-Type": "application/json" }
          : {}),
        ...(options.headers || {}),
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
      updateClearFiltersVisibility();
      loadEntries();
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
      updateClearFiltersVisibility();
      loadEntries();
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
    const hasFilters = Boolean(state.query || state.selectedMood || state.selectedTag);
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

async function loadEntries() {
  const params = new URLSearchParams();
  if (state.query.trim()) params.set("q", state.query.trim());
  if (state.selectedMood) params.set("mood", state.selectedMood);
  if (state.selectedTag) params.set("tag", state.selectedTag);
  const qs = params.toString() ? `?${params.toString()}` : "";

  try {
    state.entries = await apiFetch(`/entries${qs}`);
    renderEntriesList();
  } catch (err) {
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

async function loadHealth() {
  try {
    const health = await apiFetch("/health");
    state.health = health;
    els.healthOverall.textContent = health.status;
    els.healthTranscription.textContent = health.transcription?.ready
      ? "Ready"
      : "Unavailable";
    els.healthProcessing.textContent = health.processing?.ready
      ? "Ready"
      : "Unavailable";
    updateRecordReadiness();
  } catch {
    state.health = null;
    els.healthOverall.textContent = "Offline";
    els.healthTranscription.textContent = "Offline";
    els.healthProcessing.textContent = "Offline";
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
    renderCurrentPrompt();
  } catch {
    els.promptPreview.textContent = "Prompts unavailable while laptop is offline.";
  }
}

function getSelectedPrompt() {
  if (!state.usePrompt || !state.prompts.length) {
    return null;
  }
  return state.prompts[state.promptIndex % state.prompts.length];
}

function renderCurrentPrompt() {
  els.togglePromptBtn.setAttribute("aria-pressed", String(state.usePrompt));
  els.togglePromptBtn.textContent = state.usePrompt ? "Using prompt" : "No prompt";
  els.nextPromptBtn.disabled = !state.usePrompt || !state.prompts.length;

  if (!state.usePrompt) {
    els.promptPreview.textContent = "Freeform reflection (no prompt attached).";
    els.promptPreview.classList.add("is-muted");
    return;
  }

  els.promptPreview.classList.remove("is-muted");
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

async function processCurrentTranscript() {
  if (!state.draftSession) return;

  els.recordStatus.textContent = "Drafting your entry…";
  els.retryProcessBtn.disabled = true;
  els.reprocessDraftBtn.disabled = true;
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
    state.draftSession.draft = draft;
    renderDraftReview();
  } catch (err) {
    renderTranscriptRecovery(
      err.message || "Draft processing failed. Your transcript is preserved below."
    );
  } finally {
    els.retryProcessBtn.disabled = false;
    els.reprocessDraftBtn.disabled = false;
  }
}

function renderTranscriptRecovery(errorMessage) {
  if (!state.draftSession) return;
  els.recorderCard.hidden = true;
  els.recordPromptCard.hidden = true;
  els.draftReviewCard.hidden = true;
  els.transcriptRecoveryCard.hidden = false;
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
}

async function submitDraftForm(event) {
  event.preventDefault();
  if (!state.draftSession) return;
  els.draftError.hidden = true;
  els.saveDraftBtn.disabled = true;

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
    resetDraftSession();
    await Promise.all([loadEntries(), loadTags()]);
    switchTab("entries");
    await openEntryDetail(saved.id);
  } catch (err) {
    els.draftError.textContent = err.message || "Could not save Entry.";
    els.draftError.hidden = false;
  } finally {
    els.saveDraftBtn.disabled = false;
  }
}

function renderEntryDetail(entry) {
  state.activeEntry = entry;
  state.editing = false;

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

async function openEntryDetail(entryId) {
  try {
    const entry = await apiFetch(`/entries/${entryId}`);
    renderEntryDetail(entry);
  } catch (err) {
    els.entriesStatus.textContent = err.message || "Could not load entry.";
  }
}

function closeEntryDetail() {
  state.activeEntry = null;
  state.editing = false;
  els.detailView.hidden = true;
  els.archiveView.hidden = false;
}

function enterEditMode() {
  if (!state.activeEntry) return;
  state.editing = true;
  els.detailError.hidden = true;
  els.deleteConfirmBar.hidden = true;
  els.detailReadMode.hidden = true;
  els.detailReadActions.hidden = true;
  els.detailEditForm.hidden = false;

  els.editTitle.value = state.activeEntry.title;
  els.editMood.value = state.activeEntry.mood;
  els.editTags.value = (state.activeEntry.tags || []).join(", ");
  els.editSummary.value = state.activeEntry.summary;
  els.editActionItems.value = (state.activeEntry.action_items || []).join("\n");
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

  try {
    const updated = await apiFetch(`/entries/${state.activeEntry.id}`, {
      method: "PATCH",
      body: JSON.stringify(payload),
    });
    renderEntryDetail(updated);
    await Promise.all([loadEntries(), loadTags()]);
  } catch (err) {
    els.detailError.textContent = err.message || "Could not save changes.";
    els.detailError.hidden = false;
  }
}

async function confirmDeleteEntry() {
  if (!state.activeEntry) return;
  els.detailError.hidden = true;
  try {
    await apiFetch(`/entries/${state.activeEntry.id}`, { method: "DELETE" });
    closeEntryDetail();
    await Promise.all([loadEntries(), loadTags()]);
  } catch (err) {
    els.detailError.textContent = err.message || "Could not delete entry.";
    els.detailError.hidden = false;
  }
}

function switchTab(tabName) {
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
  }
}

function bindEvents() {
  for (const btn of els.tabButtons) {
    btn.addEventListener("click", () => switchTab(btn.dataset.tab));
  }

  let searchTimer = null;
  els.searchInput.addEventListener("input", () => {
    state.query = els.searchInput.value;
    updateClearFiltersVisibility();
    clearTimeout(searchTimer);
    searchTimer = setTimeout(() => loadEntries(), 120);
  });

  els.clearFiltersBtn.addEventListener("click", () => {
    state.query = "";
    state.selectedMood = "";
    state.selectedTag = "";
    els.searchInput.value = "";
    renderMoodFilterBar();
    renderTagFilterBar();
    updateClearFiltersVisibility();
    loadEntries();
  });

  els.detailBackBtn.addEventListener("click", closeEntryDetail);
  els.detailEditBtn.addEventListener("click", enterEditMode);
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
  els.reprocessDraftBtn.addEventListener("click", () => {
    processCurrentTranscript();
  });
  els.discardDraftBtn.addEventListener("click", resetDraftSession);
  els.draftReviewForm.addEventListener("submit", submitDraftForm);

  els.offlineRetryBtn.addEventListener("click", refreshAll);

  window.addEventListener("offline", () => setOnlineStatus(false));
  window.addEventListener("online", refreshAll);
}

async function refreshAll() {
  await Promise.all([loadHealth(), loadEntries(), loadTags(), loadPrompts()]);
}

function init() {
  renderMoodFilterBar();
  bindEvents();
  refreshAll();
  // Lightweight reachability check so shutting down the laptop surfaces the offline banner promptly.
  setInterval(() => {
    loadHealth();
  }, 5000);
}

init();

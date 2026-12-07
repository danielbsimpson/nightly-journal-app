(() => {
  const recordButton = document.querySelector("#record-button");
  const showPromptButton = document.querySelector("#show-prompt-button");
  const promptActiveCard = document.querySelector("#prompt-active-card");
  const activePromptText = document.querySelector("#active-prompt-text");
  const promptSelect = document.querySelector("#prompt-select");
  const cyclePromptButton = document.querySelector("#cycle-prompt-button");
  const dismissPromptButton = document.querySelector("#dismiss-prompt-button");
  const draftPromptSection = document.querySelector("#draft-prompt-section");
  const draftPromptText = document.querySelector("#draft-prompt-text");
  const detailPromptSection = document.querySelector("#detail-prompt-section");
  const detailPrompt = document.querySelector("#detail-prompt");
  const recordButtonLabel = document.querySelector("#record-button-label");
  const recordingHint = document.querySelector("#recording-hint");
  const recordingStatus = document.querySelector("#recording-status");
  const recordingTimer = document.querySelector("#recording-timer");
  const waveformFrame = document.querySelector("#waveform-frame");
  const waveformCanvas = document.querySelector("#waveform");
  const reviewPanel = document.querySelector("#review-panel");
  const preview = document.querySelector("#recording-preview");
  const retakeButton = document.querySelector("#retake-button");
  const transcribeButton = document.querySelector("#transcribe-button");
  const transcriptPanel = document.querySelector("#transcript-panel");
  const transcriptText = document.querySelector("#transcript-text");
  const measuredDuration = document.querySelector("#measured-duration");
  const transcriptDuration = document.querySelector("#transcript-duration");
  const actionMessage = document.querySelector("#action-message");
  const processButton = document.querySelector("#process-button");
  const processingMessage = document.querySelector("#processing-message");
  const draftPanel = document.querySelector("#draft-panel");
  const draftHeading = document.querySelector("#draft-heading");
  const draftSummary = document.querySelector("#draft-summary");
  const draftMood = document.querySelector("#draft-mood");
  const draftTags = document.querySelector("#draft-tags");
  const draftActions = document.querySelector("#draft-actions");
  const draftActionItems = document.querySelector("#draft-action-items");
  const draftCommitActions = document.querySelector("#draft-commit-actions");
  const saveEntryButton = document.querySelector("#save-entry-button");
  const discardDraftButton = document.querySelector("#discard-draft-button");
  const draftMessage = document.querySelector("#draft-message");
  const draftEyebrow = draftPanel.querySelector(".eyebrow");
  const healthMessage = document.querySelector("#health-message");
  const transcriptionIndicator = document.querySelector("#transcription-indicator");
  const processingIndicator = document.querySelector("#processing-indicator");
  const transcriptionReadiness = document.querySelector("#transcription-readiness");
  const processingReadiness = document.querySelector("#processing-readiness");
  const dateLabel = document.querySelector("#today-label");
  const entriesList = document.querySelector("#entries-list");
  const entriesStatus = document.querySelector("#entries-status");
  const entriesSearchInput = document.querySelector("#entries-search");
  const tagFilterBar = document.querySelector("#tag-filter-bar");
  const filterActionsRow = document.querySelector("#filter-actions-row");
  const clearFiltersButton = document.querySelector("#clear-filters-button");
  const newEntryButton = document.querySelector("#new-entry-button");
  const insightsButton = document.querySelector("#insights-button");
  const recordView = document.querySelector("#record-view");
  const entryDetailView = document.querySelector("#entry-detail-view");
  const insightsView = document.querySelector("#insights-view");
  const insightsBackButton = document.querySelector("#insights-back-button");
  const insightsStatus = document.querySelector("#insights-status");
  const insightsBody = document.querySelector("#insights-body");
  const insightsStreakValue = document.querySelector("#insights-streak-value");
  const insightsStreakNote = document.querySelector("#insights-streak-note");
  const insightsTotalEntries = document.querySelector("#insights-total-entries");
  const insightsTotalWords = document.querySelector("#insights-total-words");
  const insightsEmpty = document.querySelector("#insights-empty");
  const insightsMoodSection = document.querySelector("#insights-mood-section");
  const insightsMoodChart = document.querySelector("#insights-mood-chart");
  const insightsTagsSection = document.querySelector("#insights-tags-section");
  const insightsTagsList = document.querySelector("#insights-tags-list");
  const backToRecordButton = document.querySelector("#back-to-record-button");
  const detailMessage = document.querySelector("#detail-message");
  const detailBody = document.querySelector("#detail-body");
  const detailReadView = document.querySelector("#detail-read-view");
  const detailTitle = document.querySelector("#detail-title");
  const detailJournalDay = document.querySelector("#detail-journal-day");
  const detailMood = document.querySelector("#detail-mood");
  const detailDuration = document.querySelector("#detail-duration");
  const detailEdited = document.querySelector("#detail-edited");
  const detailTags = document.querySelector("#detail-tags");
  const detailSummary = document.querySelector("#detail-summary");
  const detailActions = document.querySelector("#detail-actions");
  const detailActionItems = document.querySelector("#detail-action-items");
  const detailTranscriptDisclosure = document.querySelector("#detail-transcript-disclosure");
  const detailTranscript = document.querySelector("#detail-transcript");
  const entryEditForm = document.querySelector("#entry-edit-form");
  const editTitleInput = document.querySelector("#edit-title");
  const editMoodSelect = document.querySelector("#edit-mood");
  const editSummaryInput = document.querySelector("#edit-summary");
  const editTagsInput = document.querySelector("#edit-tags");
  const editActionItemsInput = document.querySelector("#edit-action-items");
  const saveEditButton = document.querySelector("#save-edit-button");
  const cancelEditButton = document.querySelector("#cancel-edit-button");
  const editEntryButton = document.querySelector("#edit-entry-button");
  const reprocessEntryButton = document.querySelector("#reprocess-entry-button");
  const exportEntryMarkdownLink = document.querySelector("#export-entry-markdown-link");
  const exportEntryTextLink = document.querySelector("#export-entry-text-link");
  const exportEntryPdfLink = document.querySelector("#export-entry-pdf-link");
  const reprocessDraftPanel = document.querySelector("#reprocess-draft-panel");
  const reprocessDraftTitle = document.querySelector("#reprocess-draft-title");
  const reprocessDraftSummary = document.querySelector("#reprocess-draft-summary");
  const reprocessDraftMood = document.querySelector("#reprocess-draft-mood");
  const reprocessDraftTags = document.querySelector("#reprocess-draft-tags");
  const reprocessDraftActions = document.querySelector("#reprocess-draft-actions");
  const reprocessDraftActionItems = document.querySelector("#reprocess-draft-action-items");
  const applyReprocessDraftButton = document.querySelector("#apply-reprocess-draft-button");
  const discardReprocessDraftButton = document.querySelector("#discard-reprocess-draft-button");
  const deleteEntryButton = document.querySelector("#delete-entry-button");
  const deleteConfirmPanel = document.querySelector("#delete-confirm-panel");
  const confirmDeleteButton = document.querySelector("#confirm-delete-button");
  const cancelDeleteButton = document.querySelector("#cancel-delete-button");
  const lanSettingsButton = document.querySelector("#lan-settings-button");
  const weeklyReviewsButton = document.querySelector("#weekly-reviews-button");
  const weeklyReviewsView = document.querySelector("#weekly-reviews-view");
  const weeklyReviewsBackButton = document.querySelector("#weekly-reviews-back-button");
  const weeklyReviewsToggle = document.querySelector("#weekly-reviews-toggle");
  const weeklyReviewsStatus = document.querySelector("#weekly-reviews-status");
  const weeklyReviewsDisabledNote = document.querySelector("#weekly-reviews-disabled-note");
  const weeklyReviewsEmpty = document.querySelector("#weekly-reviews-empty");
  const weeklyReviewsList = document.querySelector("#weekly-reviews-list");
  const phoneSignoutButton = document.querySelector("#phone-signout-button");
  const privacyNoteText = document.querySelector("#privacy-note-text");
  const phoneLoginView = document.querySelector("#phone-login-view");
  const phoneLoginForm = document.querySelector("#phone-login-form");
  const phonePasswordInput = document.querySelector("#phone-password-input");
  const phoneLoginSubmit = document.querySelector("#phone-login-submit");
  const phoneLoginMessage = document.querySelector("#phone-login-message");
  const phoneCertSummary = document.querySelector("#phone-cert-summary");
  const phoneCertFingerprintRow = document.querySelector("#phone-cert-fingerprint-row");
  const phoneCertFingerprint = document.querySelector("#phone-cert-fingerprint");
  const phoneIosSteps = document.querySelector("#phone-ios-steps");
  const phoneAndroidSteps = document.querySelector("#phone-android-steps");
  const phoneOfflineBanner = document.querySelector("#phone-offline-banner");
  const lanSettingsView = document.querySelector("#lan-settings-view");
  const lanBackButton = document.querySelector("#lan-back-button");
  const lanStatusValue = document.querySelector("#lan-status-value");
  const lanActiveSessions = document.querySelector("#lan-active-sessions");
  const lanStatusNote = document.querySelector("#lan-status-note");
  const lanUrlsBlock = document.querySelector("#lan-urls-block");
  const lanUrlsList = document.querySelector("#lan-urls-list");
  const lanPasswordForm = document.querySelector("#lan-password-form");
  const lanNewPasswordInput = document.querySelector("#lan-new-password");
  const lanSavePasswordButton = document.querySelector("#lan-save-password-button");
  const lanRevokeSessionsButton = document.querySelector("#lan-revoke-sessions-button");
  const lanPasswordMessage = document.querySelector("#lan-password-message");
  const lanCertSection = document.querySelector("#lan-cert-section");
  const lanCertSummary = document.querySelector("#lan-cert-summary");
  const lanCertFingerprintRow = document.querySelector("#lan-cert-fingerprint-row");
  const lanCertFingerprint = document.querySelector("#lan-cert-fingerprint");
  const lanIosSteps = document.querySelector("#lan-ios-steps");
  const lanAndroidSteps = document.querySelector("#lan-android-steps");
  const canvasContext = waveformCanvas.getContext("2d");

  let transcriptionReady = false;
  let processingReady = false;
  let mediaRecorder = null;
  let audioStream = null;
  let audioContext = null;
  let animationFrame = null;
  let timerInterval = null;
  let recordingStartedAt = null;
  let recordingBlob = null;
  let recordingUrl = null;
  let audioChunks = [];
  let processingInProgress = false;
  let transcriptionInProgress = false;
  let microphoneRequestInProgress = false;
  let savingInProgress = false;
  let currentDraft = null;
  let draftSaved = false;
  let audioDurationSeconds = null;
  let entries = [];
  let availableTags = [];
  let availablePrompts = [];
  let activePrompt = null;
  let activePromptIndex = 0;
  let searchQuery = "";
  let activeTagFilter = null;
  let entriesRequestToken = 0;
  let tagsRequestToken = 0;
  let selectedEntryId = null;
  let currentDetailEntry = null;
  let detailRequestToken = 0;
  let insightsRequestToken = 0;
  let isEditingEntry = false;
  let savingEditInProgress = false;
  let reprocessingInProgress = false;
  let reprocessedDraft = null;
  let deletingInProgress = false;
  let clientMode = "desktop";
  let phoneAuthenticated = true;
  let phoneOffline = false;
  let lanPasswordBusy = false;
  let phoneLoginBusy = false;
  let weeklyReviewsEnabled = false;
  let weeklyReviews = [];
  let weeklyReviewsBusy = false;
  let weeklyReviewsRequestToken = 0;

  // Hard ceiling matching the backend's 600-second limit. The browser stops
  // capture here; the backend's measured duration remains authoritative.
  const MAX_RECORDING_SECONDS = 600;

  dateLabel.textContent = new Intl.DateTimeFormat(undefined, {
    weekday: "long",
    month: "long",
    day: "numeric",
  }).format(new Date());

  function setReadiness(indicator, label, ready, detail) {
    indicator.dataset.ready = String(ready);
    label.textContent = detail || (ready ? "Ready" : "Unavailable");
  }

  function setActionMessage(message, isError = false) {
    actionMessage.textContent = message;
    actionMessage.dataset.error = String(isError);
  }

  function setHealthMessage(message, isError = false) {
    healthMessage.textContent = message;
    healthMessage.dataset.error = String(isError);
  }

  function setStatusMessage(element, message, isError = false) {
    element.textContent = message;
    element.dataset.error = String(isError);
    element.hidden = !message;
  }

  function formatJournalDay(isoDate, options = {
    weekday: "short",
    month: "short",
    day: "numeric",
    year: "numeric",
  }) {
    const parts = String(isoDate).split("-").map(Number);
    if (parts.length !== 3 || parts.some(Number.isNaN)) {
      return String(isoDate);
    }
    const [year, month, day] = parts;
    return new Intl.DateTimeFormat(undefined, options).format(new Date(year, month - 1, day));
  }

  function formatEntryTime(isoTimestamp) {
    const parsed = new Date(isoTimestamp);
    if (Number.isNaN(parsed.getTime())) {
      return "";
    }
    return new Intl.DateTimeFormat(undefined, {
      hour: "numeric",
      minute: "2-digit",
    }).format(parsed);
  }

  function populateMoodPill(element, mood, valence) {
    element.dataset.valence = String(valence ?? 0);
    const dot = document.createElement("span");
    dot.className = "mood-dot";
    dot.setAttribute("aria-hidden", "true");
    const label = document.createElement("span");
    label.textContent = mood;
    element.replaceChildren(dot, label);
  }

  function updateSidebarSelection() {
    entriesList.querySelectorAll(".entry-list-item").forEach((button) => {
      const isSelected = button.dataset.entryId === selectedEntryId;
      if (isSelected) {
        button.setAttribute("aria-current", "true");
      } else {
        button.removeAttribute("aria-current");
      }
    });
  }

  function hasActiveFilters() {
    return Boolean(searchQuery.trim() || activeTagFilter);
  }

  function updateFilterControls() {
    filterActionsRow.hidden = !hasActiveFilters();
    tagFilterBar.querySelectorAll(".tag-filter-chip").forEach((button) => {
      button.setAttribute("aria-pressed", String(button.dataset.tag === activeTagFilter));
    });
  }

  function renderTagFilters() {
    const tagsToShow = [...availableTags];
    if (activeTagFilter && !tagsToShow.includes(activeTagFilter)) {
      tagsToShow.push(activeTagFilter);
    }

    if (tagsToShow.length === 0) {
      tagFilterBar.replaceChildren();
      tagFilterBar.hidden = true;
      updateFilterControls();
      return;
    }

    const fragment = document.createDocumentFragment();
    for (const tag of tagsToShow) {
      const chip = document.createElement("button");
      chip.type = "button";
      chip.className = "tag-filter-chip";
      chip.dataset.tag = tag;
      chip.textContent = tag;
      chip.setAttribute("aria-pressed", String(tag === activeTagFilter));
      chip.addEventListener("click", () => {
        const wasOrphan = activeTagFilter === tag && !availableTags.includes(tag);
        activeTagFilter = activeTagFilter === tag ? null : tag;
        if (wasOrphan) {
          renderTagFilters();
        } else {
          updateFilterControls();
        }
        loadEntries({ refreshTags: false });
      });
      fragment.appendChild(chip);
    }
    tagFilterBar.replaceChildren(fragment);
    tagFilterBar.hidden = false;
    filterActionsRow.hidden = !hasActiveFilters();
  }

  function clearFilters() {
    if (!hasActiveFilters()) {
      return;
    }
    searchQuery = "";
    activeTagFilter = null;
    entriesSearchInput.value = "";
    renderTagFilters();
    loadEntries({ refreshTags: false });
  }

  function renderEntriesList() {
    updateFilterControls();
    if (entries.length === 0) {
      entriesList.replaceChildren();
      if (hasActiveFilters()) {
        const trimmedQuery = searchQuery.trim();
        let emptyMessage;
        if (trimmedQuery && activeTagFilter) {
          emptyMessage = `No entries match "${trimmedQuery}" with tag "${activeTagFilter}".`;
        } else if (trimmedQuery) {
          emptyMessage = `No entries match "${trimmedQuery}".`;
        } else {
          emptyMessage = `No entries tagged "${activeTagFilter}".`;
        }
        setStatusMessage(entriesStatus, emptyMessage);
      } else {
        setStatusMessage(entriesStatus, "No saved entries yet.");
      }
      return;
    }

    if (hasActiveFilters()) {
      const matchLabel = entries.length === 1
        ? "1 matching entry"
        : `${entries.length} matching entries`;
      setStatusMessage(entriesStatus, matchLabel);
    } else {
      setStatusMessage(entriesStatus, "");
    }
    const groups = new Map();
    for (const entry of entries) {
      const dayKey = entry.journal_day;
      if (!groups.has(dayKey)) {
        groups.set(dayKey, []);
      }
      groups.get(dayKey).push(entry);
    }

    const sortedDays = Array.from(groups.keys()).sort((a, b) => b.localeCompare(a));
    const fragment = document.createDocumentFragment();

    for (const dayKey of sortedDays) {
      const section = document.createElement("section");
      section.className = "journal-day-group";
      section.dataset.journalDay = dayKey;

      const heading = document.createElement("h3");
      heading.className = "journal-day-heading";
      heading.textContent = formatJournalDay(dayKey);
      section.appendChild(heading);

      const list = document.createElement("ul");
      list.className = "day-entry-list";

      for (const entry of groups.get(dayKey)) {
        const listItem = document.createElement("li");
        const button = document.createElement("button");
        button.type = "button";
        button.className = "entry-list-item";
        button.dataset.entryId = entry.id;
        if (entry.id === selectedEntryId) {
          button.setAttribute("aria-current", "true");
        }

        const title = document.createElement("span");
        title.className = "entry-item-title";
        title.textContent = entry.title;

        const meta = document.createElement("div");
        meta.className = "entry-item-meta";

        const dayLabel = document.createElement("span");
        dayLabel.className = "entry-item-day";
        dayLabel.textContent = entry.journal_day;

        const moodPill = document.createElement("span");
        moodPill.className = "mood-pill";
        populateMoodPill(moodPill, entry.mood, entry.valence);

        meta.append(dayLabel, moodPill);

        const tags = document.createElement("ul");
        tags.className = "entry-item-tags";
        tags.setAttribute("aria-label", "Tags");
        for (const tag of entry.tags) {
          const tagItem = document.createElement("li");
          tagItem.textContent = tag;
          tags.appendChild(tagItem);
        }

        button.append(title, meta, tags);
        button.addEventListener("click", () => {
          openEntry(entry.id);
        });
        listItem.appendChild(button);
        list.appendChild(listItem);
      }

      section.appendChild(list);
      fragment.appendChild(section);
    }

    entriesList.replaceChildren(fragment);
  }

  function isDetailBusy() {
    return deletingInProgress || savingEditInProgress || reprocessingInProgress;
  }

  function updateDetailControls() {
    const busy = isDetailBusy();
    const deleteDisabled = busy || !selectedEntryId;
    deleteEntryButton.disabled = deleteDisabled;
    confirmDeleteButton.disabled = deleteDisabled;
    cancelDeleteButton.disabled = deletingInProgress;
    editEntryButton.disabled = isEditingEntry || busy || !currentDetailEntry;
    reprocessEntryButton.disabled = !processingReady || isEditingEntry || busy || !currentDetailEntry;
    applyReprocessDraftButton.disabled = !reprocessedDraft || busy || !currentDetailEntry;
    discardReprocessDraftButton.disabled = !reprocessedDraft || busy;
    saveEditButton.disabled = savingEditInProgress || deletingInProgress || !selectedEntryId;
    cancelEditButton.disabled = savingEditInProgress;
    editTitleInput.disabled = savingEditInProgress;
    editMoodSelect.disabled = savingEditInProgress;
    editSummaryInput.disabled = savingEditInProgress;
    editTagsInput.disabled = savingEditInProgress;
    editActionItemsInput.disabled = savingEditInProgress;
  }

  function clearDraftElements(elements) {
    elements.panel.hidden = true;
    elements.title.textContent = "";
    elements.summary.textContent = "";
    elements.mood.textContent = "";
    elements.tags.replaceChildren();
    elements.actionItems.replaceChildren();
    elements.actions.hidden = true;
  }

  function populateDraftElements(elements, draft) {
    elements.title.textContent = draft.title;
    elements.summary.textContent = draft.summary;
    elements.mood.textContent = `Mood: ${draft.mood}`;
    elements.tags.replaceChildren(...draft.tags.map((tag) => {
      const item = document.createElement("li");
      item.textContent = tag;
      return item;
    }));
    const actionItems = Array.isArray(draft.action_items) ? draft.action_items : [];
    elements.actionItems.replaceChildren(...actionItems.map((actionItem) => {
      const item = document.createElement("li");
      item.textContent = actionItem;
      return item;
    }));
    elements.actions.hidden = actionItems.length === 0;
    elements.panel.hidden = false;
  }

  function formatApiError(result, fallback) {
    if (typeof result?.error?.message === "string" && result.error.message.trim()) {
      return result.error.message;
    }
    if (typeof result?.detail === "string" && result.detail.trim()) {
      return result.detail;
    }
    if (Array.isArray(result?.detail) && result.detail[0]?.msg) {
      return result.detail[0].msg;
    }
    return fallback;
  }

  function formatProcessingError(result, fallback) {
    const failure = result && typeof result === "object" ? result.error : null;
    if (typeof failure?.message === "string") {
      return `${failure.code ? `${failure.code}: ` : ""}${failure.message}`;
    }
    return fallback;
  }

  const recordDraftElements = {
    panel: draftPanel,
    title: draftHeading,
    summary: draftSummary,
    mood: draftMood,
    tags: draftTags,
    actions: draftActions,
    actionItems: draftActionItems,
  };

  const reprocessDraftElements = {
    panel: reprocessDraftPanel,
    title: reprocessDraftTitle,
    summary: reprocessDraftSummary,
    mood: reprocessDraftMood,
    tags: reprocessDraftTags,
    actions: reprocessDraftActions,
    actionItems: reprocessDraftActionItems,
  };

  function clearReprocessedDraft() {
    reprocessedDraft = null;
    clearDraftElements(reprocessDraftElements);
  }

  function renderReprocessedDraft(draft) {
    reprocessedDraft = draft;
    populateDraftElements(reprocessDraftElements, draft);
  }

  function isValidDraft(result) {
    return Boolean(
      result
      && typeof result === "object"
      && !Array.isArray(result)
      && typeof result.title === "string"
      && typeof result.summary === "string"
      && typeof result.mood === "string"
      && Array.isArray(result.tags)
      && result.tags.every((tag) => typeof tag === "string")
      && (
        result.action_items === undefined
        || (Array.isArray(result.action_items)
          && result.action_items.every((item) => typeof item === "string"))
      ),
    );
  }

  function resetDeleteConfirmation() {
    deleteConfirmPanel.hidden = true;
    updateDetailControls();
  }

  function exitEditMode({ clearMessage = false } = {}) {
    isEditingEntry = false;
    entryEditForm.hidden = true;
    detailReadView.hidden = false;
    if (clearMessage) {
      setStatusMessage(detailMessage, "");
    }
    updateDetailControls();
  }

  function formatEditedTimestamp(isoTimestamp) {
    const parsed = new Date(isoTimestamp);
    if (Number.isNaN(parsed.getTime())) {
      return "";
    }
    return new Intl.DateTimeFormat(undefined, {
      month: "short",
      day: "numeric",
      year: "numeric",
      hour: "numeric",
      minute: "2-digit",
    }).format(parsed);
  }

  function renderOptionalPrompt(section, textElement, promptText) {
    const cleaned = typeof promptText === "string" ? promptText.trim() : "";
    textElement.textContent = cleaned;
    section.hidden = !cleaned;
  }

  function renderDetailEntry(entry) {
    detailTitle.textContent = entry.title;
    const timeLabel = formatEntryTime(entry.created_at);
    detailJournalDay.textContent = timeLabel
      ? `${formatJournalDay(entry.journal_day)} · ${timeLabel}`
      : formatJournalDay(entry.journal_day);
    populateMoodPill(detailMood, entry.mood, entry.valence);
    detailDuration.textContent = Number.isFinite(entry.audio_duration_seconds)
      ? formatMeasuredDuration(entry.audio_duration_seconds)
      : "";
    if (entry.edited_at) {
      const formattedEdit = formatEditedTimestamp(entry.edited_at);
      detailEdited.textContent = formattedEdit ? `Edited · ${formattedEdit}` : "Edited";
      detailEdited.hidden = false;
    } else {
      detailEdited.textContent = "";
      detailEdited.hidden = true;
    }
    detailTags.replaceChildren(...entry.tags.map((tag) => {
      const item = document.createElement("li");
      item.textContent = tag;
      return item;
    }));
    renderOptionalPrompt(detailPromptSection, detailPrompt, entry.prompt);
    detailSummary.textContent = entry.summary;

    const actionItems = Array.isArray(entry.action_items) ? entry.action_items : [];
    detailActionItems.replaceChildren(...actionItems.map((actionItem) => {
      const item = document.createElement("li");
      item.textContent = actionItem;
      return item;
    }));
    detailActions.hidden = actionItems.length === 0;
    detailTranscript.textContent = entry.raw_transcript;
    const encodedEntryId = encodeURIComponent(entry.id);
    exportEntryMarkdownLink.href = `/entries/${encodedEntryId}/export?format=markdown`;
    exportEntryTextLink.href = `/entries/${encodedEntryId}/export?format=text`;
    exportEntryPdfLink.href = `/entries/${encodedEntryId}/export?format=pdf`;
  }

  function enterEditMode(initialValues = currentDetailEntry, statusNote = "") {
    if (!currentDetailEntry || !initialValues || isEditingEntry || isDetailBusy()) {
      return;
    }
    resetDeleteConfirmation();
    clearReprocessedDraft();
    editTitleInput.value = initialValues.title;
    editMoodSelect.value = initialValues.mood;
    editSummaryInput.value = initialValues.summary;
    editTagsInput.value = initialValues.tags.join(", ");
    editActionItemsInput.value = (initialValues.action_items || []).join("\n");
    isEditingEntry = true;
    detailReadView.hidden = true;
    entryEditForm.hidden = false;
    setStatusMessage(detailMessage, statusNote);
    updateDetailControls();
    editTitleInput.focus();
  }

  async function reprocessEntry() {
    if (!selectedEntryId || !currentDetailEntry || !processingReady || isEditingEntry || isDetailBusy()) {
      return;
    }

    const entryId = selectedEntryId;
    const requestToken = detailRequestToken;
    resetDeleteConfirmation();
    clearReprocessedDraft();
    reprocessingInProgress = true;
    updateDetailControls();
    setStatusMessage(detailMessage, "Re-processing Transcript into a new Draft…");

    try {
      const response = await fetch(`/entries/${encodeURIComponent(entryId)}/reprocess`, {
        method: "POST",
        headers: { Accept: "application/json" },
      });
      let result = null;
      try {
        result = await response.json();
      } catch {
        result = null;
      }

      if (!response.ok) {
        const fallback = response.status === 404
          ? "This Entry could not be found."
          : typeof result?.detail === "string"
            ? result.detail
            : `Re-processing failed (HTTP ${response.status}).`;
        throw new Error(formatProcessingError(result, fallback));
      }

      if (!isValidDraft(result)) {
        throw new Error("The processing service returned an invalid Draft.");
      }

      if (requestToken === detailRequestToken) {
        renderReprocessedDraft(result);
        setStatusMessage(detailMessage, "New Draft ready. Your saved Entry has not been changed.");
      }
    } catch (error) {
      if (requestToken === detailRequestToken) {
        setStatusMessage(
          detailMessage,
          error.message || "Re-processing failed. Please try again.",
          true,
        );
      }
    } finally {
      reprocessingInProgress = false;
      updateDetailControls();
    }
  }

  function applyReprocessedDraftToEditForm() {
    if (!reprocessedDraft || !currentDetailEntry || isDetailBusy()) {
      return;
    }
    const draft = reprocessedDraft;
    enterEditMode(
      draft,
      "Review the Draft in the edit form and click Save changes to update this Entry, or Cancel to keep it unchanged.",
    );
  }

  function discardReprocessedDraft() {
    if (!reprocessedDraft || isDetailBusy()) {
      return;
    }
    clearReprocessedDraft();
    setStatusMessage(detailMessage, "Re-processed Draft discarded. Your saved Entry was not changed.");
    updateDetailControls();
  }

  async function saveEntryEdit(event) {
    event.preventDefault();
    if (!selectedEntryId || !currentDetailEntry || savingEditInProgress || deletingInProgress) {
      return;
    }

    const title = editTitleInput.value.trim();
    const summary = editSummaryInput.value.trim();
    const mood = editMoodSelect.value;
    const tags = editTagsInput.value
      .split(",")
      .map((tag) => tag.trim().toLowerCase())
      .filter(Boolean);
    const actionItems = editActionItemsInput.value
      .split(/\r?\n/)
      .map((item) => item.trim())
      .filter(Boolean);

    if (!title) {
      setStatusMessage(detailMessage, "Title must not be blank.", true);
      editTitleInput.focus();
      return;
    }
    if (!summary) {
      setStatusMessage(detailMessage, "Summary must not be blank.", true);
      editSummaryInput.focus();
      return;
    }
    if (tags.length < 3 || tags.length > 5) {
      setStatusMessage(detailMessage, "Please enter between 3 and 5 tags, separated by commas.", true);
      editTagsInput.focus();
      return;
    }

    const entryId = selectedEntryId;
    const requestToken = detailRequestToken;
    savingEditInProgress = true;
    updateDetailControls();
    setStatusMessage(detailMessage, "Saving changes…");

    try {
      const response = await fetch(`/entries/${encodeURIComponent(entryId)}`, {
        method: "PATCH",
        headers: {
          "Content-Type": "application/json",
          Accept: "application/json",
        },
        body: JSON.stringify({
          title,
          summary,
          mood,
          tags,
          action_items: actionItems,
        }),
      });
      let result = null;
      try {
        result = await response.json();
      } catch {
        result = null;
      }

      if (!response.ok) {
        const detail = response.status === 404
          ? "This Entry could not be found."
          : formatApiError(result, `Could not save changes (HTTP ${response.status}).`);
        throw new Error(detail);
      }

      entries = entries.map((item) => (
        item.id === entryId
          ? {
            ...item,
            title: result.title,
            mood: result.mood,
            valence: result.valence,
            tags: result.tags,
            edited_at: result.edited_at,
            journal_day: result.journal_day,
          }
          : item
      ));
      renderEntriesList();

      if (requestToken === detailRequestToken) {
        currentDetailEntry = result;
        renderDetailEntry(result);
        exitEditMode();
        setStatusMessage(detailMessage, "Changes saved.");
      }

      await loadEntries();
    } catch (error) {
      if (requestToken === detailRequestToken) {
        setStatusMessage(
          detailMessage,
          error.message || "Could not save changes. Please try again.",
          true,
        );
      }
    } finally {
      savingEditInProgress = false;
      updateDetailControls();
    }
  }

  function resetDetailViewState() {
    detailRequestToken += 1;
    selectedEntryId = null;
    currentDetailEntry = null;
    clearReprocessedDraft();
    exitEditMode();
    resetDeleteConfirmation();
  }

  function showRecordView() {
    resetDetailViewState();
    entryDetailView.hidden = true;
    insightsView.hidden = true;
    weeklyReviewsView.hidden = true;
    lanSettingsView.hidden = true;
    insightsButton.setAttribute("aria-pressed", "false");
    weeklyReviewsButton.setAttribute("aria-pressed", "false");
    lanSettingsButton.setAttribute("aria-pressed", "false");
    if (clientMode === "phone" && !phoneAuthenticated) {
      recordView.hidden = true;
      phoneLoginView.hidden = false;
      return;
    }
    phoneLoginView.hidden = true;
    recordView.hidden = false;
    updateSidebarSelection();
    resizeWaveform();
  }

  function formatValenceLabel(valence) {
    if (valence > 0) {
      return "+1";
    }
    if (valence < 0) {
      return "−1";
    }
    return "0";
  }

  function renderMoodChart(points) {
    const svgNs = "http://www.w3.org/2000/svg";
    const width = 640;
    const height = 216;
    const plotLeft = 48;
    const plotRight = 616;
    const yByValence = { 1: 32, 0: 100, "-1": 168 };

    const svg = document.createElementNS(svgNs, "svg");
    svg.setAttribute("class", "mood-chart-svg");
    svg.setAttribute("viewBox", `0 0 ${width} ${height}`);
    svg.setAttribute("role", "img");
    svg.setAttribute(
      "aria-label",
      `Mood over time across ${points.length} ${points.length === 1 ? "Entry" : "Entries"} on the fixed Valence scale`,
    );

    for (const [valence, label] of [[1, "+1"], [0, "0"], [-1, "−1"]]) {
      const y = yByValence[String(valence)];
      const line = document.createElementNS(svgNs, "line");
      line.setAttribute("class", valence === 0 ? "mood-chart-gridline mood-chart-gridline--zero" : "mood-chart-gridline");
      line.setAttribute("x1", String(plotLeft));
      line.setAttribute("x2", String(plotRight));
      line.setAttribute("y1", String(y));
      line.setAttribute("y2", String(y));
      svg.appendChild(line);

      const text = document.createElementNS(svgNs, "text");
      text.setAttribute("class", "mood-chart-axis-label");
      text.setAttribute("x", String(plotLeft - 12));
      text.setAttribute("y", String(y + 4));
      text.setAttribute("text-anchor", "end");
      text.textContent = label;
      svg.appendChild(text);
    }

    const timestamps = points.map((point) => Date.parse(point.created_at));
    const hasValidTimestamps = timestamps.every(Number.isFinite);
    const minTs = hasValidTimestamps ? Math.min(...timestamps) : 0;
    const maxTs = hasValidTimestamps ? Math.max(...timestamps) : 0;
    const timeSpan = maxTs - minTs;

    const coordinates = points.map((point, index) => {
      let x;
      if (points.length === 1) {
        x = (plotLeft + plotRight) / 2;
      } else if (hasValidTimestamps && timeSpan > 0) {
        x = plotLeft + ((timestamps[index] - minTs) / timeSpan) * (plotRight - plotLeft);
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
        coordinates.map(({ x, y }) => `${x.toFixed(1)},${y.toFixed(1)}`).join(" "),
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
        middleIndex > 0
        && middleIndex < coordinates.length - 1
        && coordinates[middleIndex].x - coordinates[0].x >= 72
        && coordinates[coordinates.length - 1].x - coordinates[middleIndex].x >= 72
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
      text.setAttribute("y", String(height - 10));
      text.setAttribute(
        "text-anchor",
        index === 0 && coordinates.length > 1
          ? "start"
          : index === coordinates.length - 1 && coordinates.length > 1
            ? "end"
            : "middle",
      );
      text.textContent = formatJournalDay(point.journal_day, {
        month: "short",
        day: "numeric",
      });
      svg.appendChild(text);
    }

    for (const { x, y, point } of coordinates) {
      const circle = document.createElementNS(svgNs, "circle");
      circle.setAttribute("class", "mood-chart-point");
      circle.setAttribute("cx", x.toFixed(1));
      circle.setAttribute("cy", y.toFixed(1));
      circle.setAttribute("r", "6");
      circle.setAttribute("tabindex", "0");
      circle.setAttribute("role", "button");
      circle.dataset.entryId = point.entry_id;
      circle.dataset.mood = point.mood;
      circle.dataset.valence = String(point.valence);
      circle.dataset.journalDay = point.journal_day;

      const pointLabel = `${point.title} · ${point.mood} (${formatValenceLabel(point.valence)}) · ${point.journal_day}`;
      circle.setAttribute("aria-label", pointLabel);

      const tooltip = document.createElementNS(svgNs, "title");
      tooltip.textContent = pointLabel;
      circle.appendChild(tooltip);

      circle.addEventListener("click", () => {
        openEntry(point.entry_id);
      });
      circle.addEventListener("keydown", (event) => {
        if (event.key === "Enter" || event.key === " ") {
          event.preventDefault();
          openEntry(point.entry_id);
        }
      });

      svg.appendChild(circle);
    }

    insightsMoodChart.replaceChildren(svg);
  }

  function renderFrequentTags(tags) {
    const maxCount = Math.max(1, ...tags.map((item) => item.count));
    const fragment = document.createDocumentFragment();

    for (const item of tags) {
      const listItem = document.createElement("li");
      const button = document.createElement("button");
      button.type = "button";
      button.className = "frequent-tag-button";
      button.dataset.tag = item.tag;
      button.dataset.count = String(item.count);

      const name = document.createElement("span");
      name.className = "frequent-tag-name";
      name.textContent = item.tag;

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

      button.append(name, track, count);
      button.addEventListener("click", () => {
        activeTagFilter = item.tag;
        renderTagFilters();
        loadEntries({ refreshTags: false });
      });

      listItem.appendChild(button);
      fragment.appendChild(listItem);
    }

    insightsTagsList.replaceChildren(fragment);
  }

  function renderInsights(data) {
    const streak = Number.isFinite(data.current_streak) ? data.current_streak : 0;
    const totalEntries = Number.isFinite(data.total_entries) ? data.total_entries : 0;
    const totalWords = Number.isFinite(data.total_words) ? data.total_words : 0;
    const points = Array.isArray(data.mood_over_time) ? data.mood_over_time : [];
    const frequentTags = Array.isArray(data.frequent_tags) ? data.frequent_tags : [];

    insightsStreakValue.textContent = streak === 1 ? "1 day" : `${streak} days`;
    insightsStreakNote.textContent = data.current_journal_day
      ? `Consecutive Journal Days · through ${formatJournalDay(data.current_journal_day)}`
      : "Consecutive Journal Days";
    insightsTotalEntries.textContent = totalEntries.toLocaleString();
    insightsTotalWords.textContent = totalWords.toLocaleString();

    if (totalEntries === 0) {
      insightsEmpty.hidden = false;
      insightsMoodSection.hidden = true;
      insightsTagsSection.hidden = true;
      insightsMoodChart.replaceChildren();
      insightsTagsList.replaceChildren();
      return;
    }

    insightsEmpty.hidden = true;
    insightsMoodSection.hidden = points.length === 0;
    if (points.length > 0) {
      renderMoodChart(points);
    } else {
      insightsMoodChart.replaceChildren();
    }

    insightsTagsSection.hidden = frequentTags.length === 0;
    if (frequentTags.length > 0) {
      renderFrequentTags(frequentTags);
    } else {
      insightsTagsList.replaceChildren();
    }
  }

  async function loadInsights() {
    const requestToken = ++insightsRequestToken;
    setStatusMessage(insightsStatus, "Loading insights…");

    try {
      const response = await fetch("/insights", { headers: { Accept: "application/json" } });
      if (!response.ok) {
        throw new Error(`Could not load insights (HTTP ${response.status}).`);
      }
      const data = await response.json();
      if (requestToken !== insightsRequestToken) {
        return;
      }
      renderInsights(data);
      insightsBody.hidden = false;
      setStatusMessage(insightsStatus, "");
    } catch (error) {
      if (requestToken !== insightsRequestToken) {
        return;
      }
      insightsBody.hidden = true;
      setStatusMessage(insightsStatus, error.message || "Could not load insights.", true);
    }
  }

  function showInsightsView() {
    if (clientMode === "phone") {
      return;
    }
    resetDetailViewState();
    recordView.hidden = true;
    entryDetailView.hidden = true;
    weeklyReviewsView.hidden = true;
    lanSettingsView.hidden = true;
    weeklyReviewsButton.setAttribute("aria-pressed", "false");
    lanSettingsButton.setAttribute("aria-pressed", "false");
    insightsView.hidden = false;
    insightsButton.setAttribute("aria-pressed", "true");
    updateSidebarSelection();
    loadInsights();
  }

  async function openEntry(entryId) {
    if (clientMode === "phone") {
      return;
    }
    const requestToken = ++detailRequestToken;
    selectedEntryId = entryId;
    currentDetailEntry = null;
    clearReprocessedDraft();
    exitEditMode();
    resetDeleteConfirmation();
    updateSidebarSelection();
    recordView.hidden = true;
    insightsView.hidden = true;
    weeklyReviewsView.hidden = true;
    lanSettingsView.hidden = true;
    insightsButton.setAttribute("aria-pressed", "false");
    weeklyReviewsButton.setAttribute("aria-pressed", "false");
    lanSettingsButton.setAttribute("aria-pressed", "false");
    entryDetailView.hidden = false;
    detailBody.hidden = true;
    setStatusMessage(detailMessage, "Loading entry…");

    try {
      const response = await fetch(`/entries/${encodeURIComponent(entryId)}`, {
        headers: { Accept: "application/json" },
      });
      if (!response.ok) {
        throw new Error(
          response.status === 404
            ? "This Entry could not be found."
            : `Could not load Entry (HTTP ${response.status}).`,
        );
      }
      const entry = await response.json();
      if (requestToken !== detailRequestToken) {
        return;
      }

      currentDetailEntry = entry;
      renderDetailEntry(entry);
      detailTranscriptDisclosure.open = false;

      setStatusMessage(detailMessage, "");
      detailBody.hidden = false;
      updateDetailControls();
    } catch (error) {
      if (requestToken !== detailRequestToken) {
        return;
      }
      setStatusMessage(detailMessage, error.message || "Could not load Entry.", true);
    }
  }

  function requestDeleteConfirmation() {
    if (!selectedEntryId || isDetailBusy()) {
      return;
    }
    clearReprocessedDraft();
    if (isEditingEntry) {
      exitEditMode();
    }
    setStatusMessage(detailMessage, "");
    deleteConfirmPanel.hidden = false;
    updateDetailControls();
    confirmDeleteButton.focus();
  }

  async function confirmDeleteEntry() {
    if (!selectedEntryId || deletingInProgress) {
      return;
    }

    const entryId = selectedEntryId;
    const requestToken = detailRequestToken;
    deletingInProgress = true;
    updateDetailControls();
    setStatusMessage(detailMessage, "Moving Entry to journal trash…");

    try {
      const response = await fetch(`/entries/${encodeURIComponent(entryId)}`, {
        method: "DELETE",
        headers: { Accept: "application/json" },
      });
      let result = null;
      try {
        result = await response.json();
      } catch {
        result = null;
      }

      if (!response.ok) {
        const detail = response.status === 404
          ? "This Entry could not be found."
          : formatApiError(result, `Could not delete Entry (HTTP ${response.status}).`);
        throw new Error(detail);
      }

      entries = entries.filter((item) => item.id !== entryId);
      renderEntriesList();

      if (requestToken === detailRequestToken) {
        selectedEntryId = null;
        currentDetailEntry = null;
        clearReprocessedDraft();
        exitEditMode();
        deleteConfirmPanel.hidden = true;
        detailBody.hidden = true;
        updateSidebarSelection();
        setStatusMessage(
          detailMessage,
          "Entry moved to journal trash. You can recover its file from .trash.",
        );
      }

      await loadEntries();
    } catch (error) {
      if (requestToken === detailRequestToken) {
        setStatusMessage(
          detailMessage,
          error.message || "Could not delete Entry. Please try again.",
          true,
        );
      }
    } finally {
      deletingInProgress = false;
      updateDetailControls();
    }
  }

  async function loadTags() {
    const requestToken = ++tagsRequestToken;
    try {
      const response = await fetch("/tags", { headers: { Accept: "application/json" } });
      if (!response.ok) {
        return;
      }
      const data = await response.json();
      if (requestToken !== tagsRequestToken || !Array.isArray(data)) {
        return;
      }
      availableTags = data.filter((tag) => typeof tag === "string");
      renderTagFilters();
    } catch {
      // Tag filter bar stays consistent with last known tags if a background refresh fails.
    }
  }

  async function loadEntries({ refreshTags = true } = {}) {
    const requestToken = ++entriesRequestToken;
    const params = new URLSearchParams();
    const trimmedQuery = searchQuery.trim();
    if (trimmedQuery) {
      params.set("q", trimmedQuery);
    }
    if (activeTagFilter) {
      params.set("tag", activeTagFilter);
    }
    const queryString = params.toString();
    const entriesUrl = queryString ? `/entries?${queryString}` : "/entries";

    const tagsPromise = refreshTags ? loadTags() : Promise.resolve();
    try {
      const response = await fetch(entriesUrl, { headers: { Accept: "application/json" } });
      if (!response.ok) {
        throw new Error(`Could not load entries (HTTP ${response.status}).`);
      }
      const data = await response.json();
      if (!Array.isArray(data)) {
        throw new Error("The journal returned an invalid entries list.");
      }
      if (requestToken !== entriesRequestToken) {
        return;
      }
      entries = data;
      renderEntriesList();
    } catch (error) {
      if (requestToken !== entriesRequestToken) {
        return;
      }
      setStatusMessage(entriesStatus, error.message || "Could not load entries.", true);
    }
    await tagsPromise;
  }

  async function loadPrompts() {
    try {
      const response = await fetch("/prompts", { headers: { Accept: "application/json" } });
      if (!response.ok) {
        return;
      }
      const data = await response.json();
      if (!Array.isArray(data)) {
        return;
      }
      availablePrompts = data.filter((item) => typeof item === "string" && item.trim());
      promptSelect.replaceChildren(...availablePrompts.map((promptText) => {
        const option = document.createElement("option");
        option.value = promptText;
        option.textContent = promptText;
        return option;
      }));
      renderPromptPicker();
      updateControls();
    } catch {
      // Optional Prompts stay hidden if the catalog cannot be loaded.
    }
  }

  function renderPromptPicker() {
    const hasPrompts = availablePrompts.length > 0;
    if (!hasPrompts || !activePrompt) {
      showPromptButton.hidden = !hasPrompts;
      promptActiveCard.hidden = true;
      activePromptText.textContent = "";
      return;
    }
    showPromptButton.hidden = true;
    promptActiveCard.hidden = false;
    activePromptText.textContent = activePrompt;
    if (promptSelect.value !== activePrompt) {
      promptSelect.value = activePrompt;
    }
  }

  function showPrompt() {
    if (availablePrompts.length === 0) {
      return;
    }
    activePromptIndex = Math.max(0, Math.min(activePromptIndex, availablePrompts.length - 1));
    activePrompt = availablePrompts[activePromptIndex];
    renderPromptPicker();
    updateControls();
  }

  function cyclePrompt() {
    if (availablePrompts.length === 0) {
      return;
    }
    activePromptIndex = (activePromptIndex + 1) % availablePrompts.length;
    activePrompt = availablePrompts[activePromptIndex];
    renderPromptPicker();
  }

  function selectPrompt(promptText) {
    const idx = availablePrompts.indexOf(promptText);
    if (idx === -1) {
      return;
    }
    activePromptIndex = idx;
    activePrompt = availablePrompts[idx];
    renderPromptPicker();
  }

  function dismissPrompt() {
    activePrompt = null;
    renderPromptPicker();
    updateControls();
  }

  function updateControls() {
    const isRecording = mediaRecorder?.state === "recording";
    const promptLocked = isRecording
      || Boolean(recordingBlob)
      || (Boolean(transcriptText.value.trim()) && !draftSaved)
      || (currentDraft !== null && !draftSaved)
      || processingInProgress
      || transcriptionInProgress
      || microphoneRequestInProgress
      || savingInProgress;
    showPromptButton.disabled = promptLocked || availablePrompts.length === 0;
    promptSelect.disabled = promptLocked;
    cyclePromptButton.disabled = promptLocked || availablePrompts.length < 2;
    dismissPromptButton.disabled = promptLocked;
    const phoneBlocked = clientMode === "phone" && (!phoneAuthenticated || phoneOffline);
    phoneOfflineBanner.hidden = !(clientMode === "phone" && phoneAuthenticated && phoneOffline);
    recordButton.disabled = !isRecording && (
      phoneBlocked
      || !transcriptionReady
      || Boolean(recordingBlob)
      || (currentDraft !== null && !draftSaved)
      || processingInProgress
      || transcriptionInProgress
      || microphoneRequestInProgress
    );
    recordButton.setAttribute("aria-pressed", String(isRecording));
    recordButtonLabel.textContent = isRecording ? "Stop recording" : "Start recording";
    transcribeButton.disabled = phoneBlocked
      || !recordingBlob
      || !transcriptionReady
      || isRecording
      || transcriptionInProgress
      || processingInProgress;
    retakeButton.disabled = phoneBlocked
      || !recordingBlob
      || !transcriptionReady
      || transcriptionInProgress
      || processingInProgress;
    processButton.disabled = phoneBlocked
      || !transcriptText.value.trim()
      || !processingReady
      || transcriptionInProgress
      || processingInProgress
      || (currentDraft !== null && !draftSaved);
    saveEntryButton.disabled = phoneBlocked
      || !currentDraft
      || draftSaved
      || savingInProgress
      || !Number.isFinite(audioDurationSeconds)
      || audioDurationSeconds <= 0;
    discardDraftButton.disabled = !currentDraft || draftSaved || savingInProgress;
  }

  function formatTime(totalSeconds) {
    const minutes = Math.floor(totalSeconds / 60).toString().padStart(2, "0");
    const seconds = Math.floor(totalSeconds % 60).toString().padStart(2, "0");
    return `${minutes}:${seconds}`;
  }

  function formatMeasuredDuration(seconds) {
    const roundedSeconds = Math.round(seconds);
    const minutes = Math.floor(roundedSeconds / 60);
    const remainingSeconds = roundedSeconds % 60;
    return minutes > 0
      ? `Server-measured duration: ${minutes} min ${remainingSeconds} sec`
      : `Server-measured duration: ${remainingSeconds} sec`;
  }

  function updateTimer() {
    if (recordingStartedAt === null) {
      return;
    }

    const elapsedSeconds = (performance.now() - recordingStartedAt) / 1000;
    if (elapsedSeconds >= MAX_RECORDING_SECONDS) {
      recordingTimer.textContent = formatTime(MAX_RECORDING_SECONDS);
      if (mediaRecorder?.state === "recording") {
        recordingHint.textContent = "Reached the 10-minute limit — review your recording below.";
        stopRecording();
      }
      return;
    }

    recordingTimer.textContent = formatTime(elapsedSeconds);
  }

  function stopTimer() {
    if (timerInterval !== null) {
      window.clearInterval(timerInterval);
      timerInterval = null;
    }
    updateTimer();
    recordingStartedAt = null;
  }

  function resizeWaveform() {
    const { width, height } = waveformCanvas.getBoundingClientRect();
    const scale = window.devicePixelRatio || 1;
    waveformCanvas.width = Math.max(1, Math.floor(width * scale));
    waveformCanvas.height = Math.max(1, Math.floor(height * scale));
    canvasContext.setTransform(scale, 0, 0, scale, 0, 0);
    drawIdleWaveform();
  }

  function drawIdleWaveform() {
    const { width, height } = waveformCanvas.getBoundingClientRect();
    canvasContext.clearRect(0, 0, width, height);
    canvasContext.fillStyle = "rgba(217, 166, 135, 0.38)";
    const barWidth = 3;
    const gap = 5;
    const count = Math.floor(width / (barWidth + gap));

    for (let index = 0; index < count; index += 1) {
      const variation = Math.abs(Math.sin(index * 0.42) * Math.cos(index * 0.13));
      const barHeight = 4 + variation * (height * 0.28);
      const x = index * (barWidth + gap);
      canvasContext.fillRect(x, (height - barHeight) / 2, barWidth, barHeight);
    }
  }

  function drawLiveWaveform(analyser) {
    const samples = new Uint8Array(analyser.fftSize);

    function draw() {
      const { width, height } = waveformCanvas.getBoundingClientRect();
      analyser.getByteTimeDomainData(samples);
      canvasContext.clearRect(0, 0, width, height);
      canvasContext.fillStyle = "rgba(239, 189, 157, 0.8)";
      const barWidth = 3;
      const gap = 5;
      const count = Math.floor(width / (barWidth + gap));
      const sampleStep = Math.max(1, Math.floor(samples.length / count));

      for (let index = 0; index < count; index += 1) {
        const amplitude = Math.abs(samples[index * sampleStep] - 128) / 128;
        const barHeight = Math.max(4, amplitude * height * 1.5);
        canvasContext.fillRect(
          index * (barWidth + gap),
          (height - barHeight) / 2,
          barWidth,
          barHeight,
        );
      }

      animationFrame = window.requestAnimationFrame(draw);
    }

    draw();
  }

  function stopWaveform() {
    if (animationFrame !== null) {
      window.cancelAnimationFrame(animationFrame);
      animationFrame = null;
    }
    if (audioContext) {
      const context = audioContext;
      audioContext = null;
      context.close().catch((error) => {
        console.error("Unable to close audio visualization context.", error);
      });
    }
    resizeWaveform();
  }

  function stopTracks() {
    if (!audioStream) {
      return;
    }
    audioStream.getTracks().forEach((track) => track.stop());
    audioStream = null;
  }

  function releaseRecordingUrl() {
    if (recordingUrl) {
      URL.revokeObjectURL(recordingUrl);
      recordingUrl = null;
    }
  }

  function clearRecording() {
    stopTracks();
    stopTimer();
    stopWaveform();
    releaseRecordingUrl();
    recordingBlob = null;
    audioChunks = [];
    audioDurationSeconds = null;
    mediaRecorder = null;
    preview.removeAttribute("src");
    preview.load();
    reviewPanel.hidden = true;
    clearTranscript();
    measuredDuration.textContent = "";
    transcriptDuration.textContent = "";
    recordingTimer.textContent = "00:00";
    waveformFrame.dataset.recording = "false";
    recordingStatus.textContent = "Ready when you are";
    recordingHint.textContent = "Allow microphone access when your browser asks.";
    setActionMessage("");
    setProcessingMessage("");
    updateControls();
    updateDetailControls();
  }

  function clearTranscript() {
    transcriptPanel.hidden = true;
    transcriptText.value = "";
    clearDraftElements(recordDraftElements);
    renderOptionalPrompt(draftPromptSection, draftPromptText, null);
    draftCommitActions.hidden = true;
    draftMessage.textContent = "";
    draftMessage.dataset.error = "false";
    currentDraft = null;
    draftSaved = false;
    audioDurationSeconds = null;
    measuredDuration.textContent = "";
    transcriptDuration.textContent = "";
    setProcessingMessage("");
  }

  function setProcessingMessage(message, isError = false) {
    processingMessage.textContent = message;
    processingMessage.dataset.error = String(isError);
  }

  function renderDraft(draft) {
    currentDraft = draft;
    draftSaved = false;
    draftEyebrow.textContent = "Not saved";
    draftCommitActions.hidden = false;
    draftMessage.textContent = "";
    draftMessage.dataset.error = "false";
    renderOptionalPrompt(draftPromptSection, draftPromptText, activePrompt);
    populateDraftElements(recordDraftElements, draft);
  }

  function chooseMimeType() {
    if (typeof MediaRecorder.isTypeSupported !== "function") {
      return "";
    }

    return [
      "audio/webm;codecs=opus",
      "audio/webm",
      "audio/mp4",
      "audio/ogg;codecs=opus",
    ].find((type) => MediaRecorder.isTypeSupported(type)) || "";
  }

  function extensionForMimeType(mimeType) {
    if (mimeType.includes("mp4")) {
      return "mp4";
    }
    if (mimeType.includes("ogg")) {
      return "ogg";
    }
    return "webm";
  }

  async function startRecording() {
    if (
      (clientMode === "phone" && (!phoneAuthenticated || phoneOffline))
      || !transcriptionReady
      || recordingBlob
      || processingInProgress
      || transcriptionInProgress
      || microphoneRequestInProgress
    ) {
      return;
    }

    if (!navigator.mediaDevices?.getUserMedia || typeof MediaRecorder === "undefined") {
      setActionMessage("This browser does not support microphone recording.", true);
      return;
    }

    setActionMessage("");
    microphoneRequestInProgress = true;
    updateControls();
    recordingHint.textContent = "Requesting microphone access…";

    try {
      audioStream = await navigator.mediaDevices.getUserMedia({ audio: true });
      if (audioStream.getAudioTracks().length === 0) {
        stopTracks();
        throw new Error("No microphone audio track was provided.");
      }

      const mimeType = chooseMimeType();
      mediaRecorder = mimeType
        ? new MediaRecorder(audioStream, { mimeType })
        : new MediaRecorder(audioStream);
      audioChunks = [];

      mediaRecorder.addEventListener("dataavailable", (event) => {
        if (event.data.size > 0) {
          audioChunks.push(event.data);
        }
      });

      mediaRecorder.addEventListener("error", (event) => {
        const detail = event.error?.message || "The browser could not record audio.";
        setActionMessage(detail, true);
        recordingStatus.textContent = "Recording failed";
      });

      mediaRecorder.addEventListener("stop", () => {
        stopTimer();
        stopTracks();
        stopWaveform();
        waveformFrame.dataset.recording = "false";

        if (audioChunks.length === 0) {
          recordingStatus.textContent = "No audio was captured";
          setActionMessage("No audio was captured. Check your microphone and try again.", true);
          mediaRecorder = null;
          updateControls();
          return;
        }

        const actualMimeType = mediaRecorder.mimeType || audioChunks[0].type || mimeType;
        recordingBlob = new Blob(audioChunks, { type: actualMimeType || "audio/webm" });
        recordingUrl = URL.createObjectURL(recordingBlob);
        preview.src = recordingUrl;
        reviewPanel.hidden = false;
        recordingStatus.textContent = "Recording ready to review";
        recordingHint.textContent = "Listen back, then transcribe when you’re ready.";
        updateControls();
      });

      mediaRecorder.start();
      microphoneRequestInProgress = false;
      clearTranscript();
      recordingStartedAt = performance.now();
      recordingTimer.textContent = "00:00";
      timerInterval = window.setInterval(updateTimer, 250);
      waveformFrame.dataset.recording = "true";
      recordingStatus.textContent = "Listening…";
      recordingHint.textContent = "Your audio is only held in memory on this device.";

      try {
        audioContext = new AudioContext();
        const source = audioContext.createMediaStreamSource(audioStream);
        const analyser = audioContext.createAnalyser();
        analyser.fftSize = 256;
        source.connect(analyser);
        drawLiveWaveform(analyser);
      } catch (error) {
        stopWaveform();
        console.warn("Live waveform is unavailable in this browser.", error);
      }

      updateControls();
    } catch (error) {
      microphoneRequestInProgress = false;
      stopTracks();
      stopTimer();
      stopWaveform();
      mediaRecorder = null;
      waveformFrame.dataset.recording = "false";
      recordingStatus.textContent = "Ready when you are";
      recordingHint.textContent = "Allow microphone access when your browser asks.";
      const detail = error.name === "NotAllowedError"
        ? "Microphone access was denied. Allow access in your browser settings and try again."
        : error.name === "NotFoundError"
          ? "No microphone was found. Connect a microphone and try again."
          : `Could not start recording: ${error.message || "the browser could not access a microphone."}`;
      setActionMessage(detail, true);
      updateControls();
    }
  }

  function stopRecording() {
    if (mediaRecorder?.state === "recording") {
      recordingStatus.textContent = "Preparing your recording…";
      mediaRecorder.stop();
      updateControls();
    }
  }

  async function transcribeRecording() {
    if (!recordingBlob || !transcriptionReady) {
      return;
    }

    const mimeType = recordingBlob.type || "audio/webm";
    const filename = `recording.${extensionForMimeType(mimeType)}`;
    const formData = new FormData();
    formData.append("audio", recordingBlob, filename);
    transcriptionInProgress = true;
    draftPanel.hidden = true;
    setActionMessage("Transcribing on your device…");
    updateControls();

    try {
      const response = await fetch("/transcribe", {
        method: "POST",
        body: formData,
      });

      if (!response.ok) {
        if (handleUnauthorizedPhoneResponse(response)) {
          return;
        }
        let errorPayload = null;
        try {
          errorPayload = await response.json();
        } catch {
          errorPayload = null;
        }
        throw new Error(
          formatApiError(errorPayload, `Transcription failed (HTTP ${response.status}).`),
        );
      }

      const result = await response.json();
      if (typeof result.transcript !== "string" || result.transcript.trim() === "") {
        throw new Error("The transcription service returned an empty transcript.");
      }

      transcriptText.value = result.transcript;
      draftPanel.hidden = true;
      transcriptPanel.hidden = false;
      transcriptPanel.scrollIntoView({ behavior: "smooth", block: "nearest" });
      const duration = result.audio_duration_seconds;
      const durationText = Number.isFinite(duration) && duration >= 0
        ? formatMeasuredDuration(duration)
        : "";
      audioDurationSeconds = Number.isFinite(duration) && duration > 0 ? duration : null;
      measuredDuration.textContent = durationText;
      transcriptDuration.textContent = durationText;
      releaseRecordingUrl();
      recordingBlob = null;
      audioChunks = [];
      preview.removeAttribute("src");
      preview.load();
      reviewPanel.hidden = true;
      recordingStatus.textContent = "Recording discarded";
      recordingHint.textContent = "The recording was discarded after transcription.";
      setActionMessage("Transcription complete. The recording was discarded; review your words below.");
    } catch (error) {
      setActionMessage(error.message || "Transcription failed. Please try again.", true);
    } finally {
      transcriptionInProgress = false;
      updateControls();
    }
  }

  async function processTranscript() {
    const transcript = transcriptText.value.trim();
    if (!transcript || !processingReady || processingInProgress) {
      return;
    }

    processingInProgress = true;
    setProcessingMessage("Preparing your Draft…");
    draftPanel.hidden = true;
    updateControls();

    try {
      const payload = activePrompt
        ? { transcript, prompt: activePrompt }
        : { transcript };
      const response = await fetch("/process", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(payload),
      });
      const result = await response.json();

      if (!response.ok) {
        if (handleUnauthorizedPhoneResponse(response)) {
          return;
        }
        throw new Error(formatProcessingError(result, `Processing failed (HTTP ${response.status}).`));
      }
      if (!isValidDraft(result)) {
        throw new Error("The processing service returned an invalid Draft.");
      }

      renderDraft(result);
      setProcessingMessage("Draft ready. It has not been saved.");
    } catch (error) {
      setProcessingMessage(error.message || "Processing failed. Please try again.", true);
    } finally {
      processingInProgress = false;
      updateControls();
    }
  }

  async function saveDraft() {
    if (!currentDraft || draftSaved || savingInProgress) {
      return;
    }

    if (!transcriptText.value.trim() || !Number.isFinite(audioDurationSeconds)) {
      draftMessage.textContent = "The Transcript or measured Recording duration is unavailable.";
      draftMessage.dataset.error = "true";
      return;
    }

    savingInProgress = true;
    draftMessage.textContent = "Saving your Entry…";
    draftMessage.dataset.error = "false";
    updateControls();

    try {
      const response = await fetch("/entries", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          ...currentDraft,
          raw_transcript: transcriptText.value,
          audio_duration_seconds: audioDurationSeconds,
          ...(activePrompt ? { prompt: activePrompt } : {}),
        }),
      });
      let result = null;
      try {
        result = await response.json();
      } catch {
        result = null;
      }

      if (!response.ok) {
        if (handleUnauthorizedPhoneResponse(response)) {
          return;
        }
        throw new Error(formatApiError(result, `Saving failed (HTTP ${response.status}).`));
      }
      if (!result || typeof result.id !== "string") {
        throw new Error("The journal returned an invalid saved Entry.");
      }

      draftSaved = true;
      activePrompt = null;
      renderPromptPicker();
      draftEyebrow.textContent = "Saved entry";
      draftCommitActions.hidden = true;
      const savedCopy = clientMode === "phone"
        ? "Entry saved to your desktop journal."
        : "Entry saved to your journal.";
      draftMessage.textContent = savedCopy;
      setProcessingMessage(savedCopy);
      if (clientMode !== "phone") {
        await loadEntries();
      }
    } catch (error) {
      draftMessage.textContent = error.message || "Saving failed. Please try again.";
      draftMessage.dataset.error = "true";
    } finally {
      savingInProgress = false;
      updateControls();
    }
  }

  function discardDraft() {
    if (!currentDraft || draftSaved || savingInProgress) {
      return;
    }

    currentDraft = null;
    draftSaved = false;
    draftPanel.hidden = true;
    renderOptionalPrompt(draftPromptSection, draftPromptText, null);
    draftMessage.textContent = "";
    draftMessage.dataset.error = "false";
    draftCommitActions.hidden = true;
    setProcessingMessage("Draft discarded. It was not saved.");
    updateControls();
    updateDetailControls();
  }

  async function loadHealth() {
    try {
      const response = await fetch("/health", { headers: { Accept: "application/json" } });
      if (handleUnauthorizedPhoneResponse(response)) {
        return;
      }
      if (!response.ok) {
        throw new Error(`Health check failed (HTTP ${response.status}).`);
      }

      const health = await response.json();
      const transcriptionState = health.transcription?.ready;
      const processingState = health.processing?.ready;
      if (typeof transcriptionState !== "boolean" || typeof processingState !== "boolean") {
        throw new Error("Health check returned an invalid readiness response.");
      }

      transcriptionReady = transcriptionState;
      processingReady = processingState;
      const transcriptionDetail = transcriptionReady && health.transcription.device
        ? `Ready · ${health.transcription.device}`
        : transcriptionReady
          ? "Ready"
          : "Unavailable";
      setReadiness(transcriptionIndicator, transcriptionReadiness, transcriptionReady, transcriptionDetail);
      setReadiness(
        processingIndicator,
        processingReadiness,
        processingReady,
        processingReady ? "Ready" : "Unavailable",
      );
      setHealthMessage(
        health.status === "degraded"
          ? "Some local services are unavailable. Recording and transcription follow transcription readiness."
          : "Connected to your local journal.",
      );
    } catch (error) {
      transcriptionReady = false;
      processingReady = false;
      setReadiness(transcriptionIndicator, transcriptionReadiness, false, "Unavailable");
      setReadiness(processingIndicator, processingReadiness, false, "Unavailable");
      setHealthMessage(error.message || "Could not connect to the local journal.", true);
    }

    updateControls();
    updateDetailControls();
  }

  recordButton.addEventListener("click", () => {
    if (mediaRecorder?.state === "recording") {
      stopRecording();
    } else {
      startRecording();
    }
  });

  retakeButton.addEventListener("click", async () => {
    clearRecording();
    await startRecording();
  });

  showPromptButton.addEventListener("click", showPrompt);
  cyclePromptButton.addEventListener("click", cyclePrompt);
  dismissPromptButton.addEventListener("click", dismissPrompt);
  promptSelect.addEventListener("change", () => {
    selectPrompt(promptSelect.value);
  });
  transcribeButton.addEventListener("click", transcribeRecording);
  processButton.addEventListener("click", processTranscript);
  saveEntryButton.addEventListener("click", saveDraft);
  discardDraftButton.addEventListener("click", discardDraft);
  newEntryButton.addEventListener("click", showRecordView);
  insightsButton.addEventListener("click", showInsightsView);
  insightsBackButton.addEventListener("click", showRecordView);
  backToRecordButton.addEventListener("click", showRecordView);
  entriesSearchInput.addEventListener("input", () => {
    searchQuery = entriesSearchInput.value;
    updateFilterControls();
    loadEntries({ refreshTags: false });
  });
  clearFiltersButton.addEventListener("click", clearFilters);
  editEntryButton.addEventListener("click", () => {
    enterEditMode();
  });
  reprocessEntryButton.addEventListener("click", reprocessEntry);
  applyReprocessDraftButton.addEventListener("click", applyReprocessedDraftToEditForm);
  discardReprocessDraftButton.addEventListener("click", discardReprocessedDraft);
  entryEditForm.addEventListener("submit", saveEntryEdit);
  cancelEditButton.addEventListener("click", () => {
    if (!savingEditInProgress) {
      exitEditMode({ clearMessage: true });
    }
  });
  deleteEntryButton.addEventListener("click", requestDeleteConfirmation);
  confirmDeleteButton.addEventListener("click", confirmDeleteEntry);
  cancelDeleteButton.addEventListener("click", () => {
    if (!deletingInProgress) {
      resetDeleteConfirmation();
    }
  });
  window.addEventListener("resize", resizeWaveform);
  window.addEventListener("beforeunload", (event) => {
    stopTimer();
    stopWaveform();
    stopTracks();
    releaseRecordingUrl();
    if ((currentDraft && !draftSaved) || reprocessedDraft) {
      event.preventDefault();
      event.returnValue = "";
    }
  });

  function renderInstructionSteps(listEl, steps) {
    const fragment = document.createDocumentFragment();
    for (const step of steps || []) {
      const li = document.createElement("li");
      li.textContent = step;
      fragment.appendChild(li);
    }
    listEl.replaceChildren(fragment);
  }

  function renderTrustInstructions(instructions, targets) {
    if (!instructions) {
      return;
    }
    targets.summary.textContent = instructions.summary || "";
    if (instructions.fingerprint_sha256) {
      targets.fingerprint.textContent = instructions.fingerprint_sha256;
      targets.fingerprintRow.hidden = false;
    } else {
      targets.fingerprint.textContent = "";
      targets.fingerprintRow.hidden = true;
    }
    renderInstructionSteps(targets.iosSteps, instructions.ios);
    renderInstructionSteps(targets.androidSteps, instructions.android);
  }

  function resetPhoneToLogin(message, isError = false) {
    clearRecording();
    phoneAuthenticated = false;
    phoneSignoutButton.hidden = true;
    recordView.hidden = true;
    phoneLoginView.hidden = false;
    phoneLoginMessage.textContent = message;
    phoneLoginMessage.dataset.error = String(isError);
    updateControls();
  }

  function handleUnauthorizedPhoneResponse(response) {
    if (clientMode !== "phone" || response.status !== 401) {
      return false;
    }
    resetPhoneToLogin(
      "Your phone session was signed out. Enter the current LAN password to continue.",
      true,
    );
    return true;
  }

  function syncPhoneConnectivity() {
    if (clientMode !== "phone") {
      phoneOffline = false;
      return;
    }
    phoneOffline = navigator.onLine === false;
    if (phoneOffline && mediaRecorder?.state === "recording") {
      stopRecording();
    }
    updateControls();
  }

  async function loadLanStatus() {
    try {
      const response = await fetch("/lan/status", { headers: { Accept: "application/json" } });
      if (!response.ok) {
        throw new Error(`Could not load LAN capture status (HTTP ${response.status}).`);
      }
      const status = await response.json();
      lanStatusValue.textContent = status.enabled
        ? `Enabled (HTTPS on ${status.host}:${status.port})`
        : `Disabled (localhost only · ${status.host}:${status.port})`;
      lanActiveSessions.textContent = String(status.active_phone_sessions ?? 0);
      lanRevokeSessionsButton.disabled = lanPasswordBusy || (status.active_phone_sessions ?? 0) === 0;
      lanSavePasswordButton.textContent = status.password_configured
        ? "Change LAN password"
        : "Set LAN password";

      if (status.enabled) {
        lanStatusNote.textContent = status.password_configured
          ? "Phone capture is active over HTTPS. Phones can only record, review a Draft, and save an Entry."
          : "Phone capture is active over HTTPS. Set a shared LAN password below before signing in from a phone.";
        if (Array.isArray(status.lan_urls) && status.lan_urls.length > 0) {
          const fragment = document.createDocumentFragment();
          for (const url of status.lan_urls) {
            const li = document.createElement("li");
            const code = document.createElement("code");
            code.textContent = url;
            li.appendChild(code);
            fragment.appendChild(li);
          }
          lanUrlsList.replaceChildren(fragment);
          lanUrlsBlock.hidden = false;
        } else {
          lanUrlsBlock.hidden = true;
        }
        if (status.trust_instructions) {
          renderTrustInstructions(status.trust_instructions, {
            summary: lanCertSummary,
            fingerprint: lanCertFingerprint,
            fingerprintRow: lanCertFingerprintRow,
            iosSteps: lanIosSteps,
            androidSteps: lanAndroidSteps,
          });
          lanCertSection.hidden = false;
        } else {
          lanCertSection.hidden = true;
        }
      } else {
        lanStatusNote.textContent = "LAN phone capture is off by default and the server is bound strictly to localhost. To enable it, set LAN_CAPTURE_ENABLED=true in .env and restart the server.";
        lanUrlsBlock.hidden = true;
        lanCertSection.hidden = true;
      }
    } catch (error) {
      lanStatusValue.textContent = "Unavailable";
      lanStatusNote.textContent = error.message || "Could not load LAN capture status.";
    }
  }

  function showLanSettingsView() {
    if (clientMode === "phone") {
      return;
    }
    resetDetailViewState();
    recordView.hidden = true;
    entryDetailView.hidden = true;
    insightsView.hidden = true;
    weeklyReviewsView.hidden = true;
    insightsButton.setAttribute("aria-pressed", "false");
    weeklyReviewsButton.setAttribute("aria-pressed", "false");
    lanSettingsView.hidden = false;
    lanSettingsButton.setAttribute("aria-pressed", "true");
    lanPasswordMessage.textContent = "";
    lanPasswordMessage.dataset.error = "false";
    updateSidebarSelection();
    loadLanStatus();
  }

  async function submitLanPassword(event) {
    event.preventDefault();
    if (lanPasswordBusy) {
      return;
    }
    const password = lanNewPasswordInput.value;
    if (!password || password.length < 8) {
      lanPasswordMessage.textContent = "LAN password must be at least 8 characters.";
      lanPasswordMessage.dataset.error = "true";
      return;
    }
    lanPasswordBusy = true;
    lanSavePasswordButton.disabled = true;
    lanRevokeSessionsButton.disabled = true;
    lanPasswordMessage.textContent = "Updating LAN password…";
    lanPasswordMessage.dataset.error = "false";
    try {
      const response = await fetch("/lan/password", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ password }),
      });
      const result = await response.json();
      if (!response.ok) {
        throw new Error(formatApiError(result, `Could not update LAN password (HTTP ${response.status}).`));
      }
      lanNewPasswordInput.value = "";
      const revoked = Number(result.revoked_sessions || 0);
      lanPasswordMessage.textContent = revoked > 0
        ? `LAN password updated. Signed out ${revoked} active phone ${revoked === 1 ? "session" : "sessions"}.`
        : "LAN password updated.";
      lanPasswordMessage.dataset.error = "false";
    } catch (error) {
      lanPasswordMessage.textContent = error.message || "Could not update LAN password.";
      lanPasswordMessage.dataset.error = "true";
    } finally {
      lanPasswordBusy = false;
      lanSavePasswordButton.disabled = false;
      await loadLanStatus();
    }
  }

  async function revokeAllPhoneSessions() {
    if (lanPasswordBusy) {
      return;
    }
    lanPasswordBusy = true;
    lanRevokeSessionsButton.disabled = true;
    try {
      const response = await fetch("/lan/sessions/revoke", { method: "POST" });
      const result = await response.json();
      if (!response.ok) {
        throw new Error(formatApiError(result, `Could not sign out phones (HTTP ${response.status}).`));
      }
      const revoked = Number(result.revoked_sessions || 0);
      lanPasswordMessage.textContent = revoked > 0
        ? `Signed out ${revoked} active phone ${revoked === 1 ? "session" : "sessions"}.`
        : "No active phone sessions to sign out.";
      lanPasswordMessage.dataset.error = "false";
    } catch (error) {
      lanPasswordMessage.textContent = error.message || "Could not sign out phones.";
      lanPasswordMessage.dataset.error = "true";
    } finally {
      lanPasswordBusy = false;
      await loadLanStatus();
    }
  }

  async function submitPhoneLogin(event) {
    event.preventDefault();
    if (phoneLoginBusy) {
      return;
    }
    const password = phonePasswordInput.value;
    if (!password) {
      phoneLoginMessage.textContent = "Enter the shared LAN password.";
      phoneLoginMessage.dataset.error = "true";
      return;
    }
    phoneLoginBusy = true;
    phoneLoginSubmit.disabled = true;
    phoneLoginMessage.textContent = "Signing in…";
    phoneLoginMessage.dataset.error = "false";
    try {
      const response = await fetch("/lan/login", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ password }),
      });
      const result = await response.json();
      if (!response.ok) {
        throw new Error(formatApiError(result, `Sign-in failed (HTTP ${response.status}).`));
      }
      phonePasswordInput.value = "";
      phoneAuthenticated = true;
      phoneLoginMessage.textContent = "";
      phoneLoginView.hidden = true;
      phoneSignoutButton.hidden = false;
      recordView.hidden = false;
      syncPhoneConnectivity();
      resizeWaveform();
      await Promise.all([loadHealth(), loadPrompts()]);
    } catch (error) {
      phoneLoginMessage.textContent = error.message || "Sign-in failed.";
      phoneLoginMessage.dataset.error = "true";
    } finally {
      phoneLoginBusy = false;
      phoneLoginSubmit.disabled = false;
    }
  }

  async function signOutPhone() {
    try {
      await fetch("/lan/logout", { method: "POST" });
    } catch {
      // Ignore network errors when signing out locally.
    }
    resetPhoneToLogin("Signed out.", false);
  }

  function isLoopbackLocation() {
    const hostname = (window.location.hostname || "").toLowerCase();
    return hostname === "localhost" || hostname === "127.0.0.1" || hostname === "::1" || hostname === "[::1]";
  }

  async function initializeSession() {
    try {
      const response = await fetch("/lan/session", { headers: { Accept: "application/json" } });
      if (response.ok) {
        const session = await response.json();
        if (session.client_mode === "phone") {
          clientMode = "phone";
          phoneAuthenticated = Boolean(session.authenticated);
          document.body.dataset.clientMode = "phone";
          privacyNoteText.textContent = "LAN phone capture · Archive hidden";
          if (session.trust_instructions) {
            renderTrustInstructions(session.trust_instructions, {
              summary: phoneCertSummary,
              fingerprint: phoneCertFingerprint,
              fingerprintRow: phoneCertFingerprintRow,
              iosSteps: phoneIosSteps,
              androidSteps: phoneAndroidSteps,
            });
          }
          if (!phoneAuthenticated) {
            recordView.hidden = true;
            phoneLoginView.hidden = false;
            phoneSignoutButton.hidden = true;
            if (!session.password_configured) {
              phoneLoginMessage.textContent = "Set a shared LAN password on the desktop before signing in.";
              phoneLoginMessage.dataset.error = "true";
            }
            updateControls();
            return;
          }
          phoneLoginView.hidden = true;
          phoneSignoutButton.hidden = false;
          recordView.hidden = false;
          syncPhoneConnectivity();
          resizeWaveform();
          await Promise.all([loadHealth(), loadPrompts()]);
          return;
        }
      }
    } catch {
      if (!isLoopbackLocation()) {
        clientMode = "phone";
        document.body.dataset.clientMode = "phone";
        privacyNoteText.textContent = "LAN phone capture · Archive hidden";
        resetPhoneToLogin(
          "Could not reach your desktop journal over the local network. Offline capture is not supported.",
          true,
        );
        return;
      }
    }

    clientMode = "desktop";
    phoneAuthenticated = true;
    document.body.dataset.clientMode = "desktop";
    await Promise.all([loadHealth(), loadEntries(), loadPrompts(), syncWeeklyReviews({ silent: true })]);
  }

  function formatWeekRange(weekStart, weekEnd) {
    const startLabel = formatJournalDay(weekStart, { month: "short", day: "numeric" });
    const endLabel = formatJournalDay(weekEnd, { month: "short", day: "numeric", year: "numeric" });
    return `${startLabel} – ${endLabel}`;
  }

  function renderWeeklyReviews() {
    weeklyReviewsToggle.checked = weeklyReviewsEnabled;
    weeklyReviewsToggle.disabled = weeklyReviewsBusy;

    if (!weeklyReviewsEnabled) {
      weeklyReviewsDisabledNote.hidden = false;
      weeklyReviewsEmpty.hidden = true;
      weeklyReviewsList.hidden = true;
      weeklyReviewsList.replaceChildren();
      return;
    }

    weeklyReviewsDisabledNote.hidden = true;
    if (!weeklyReviews.length) {
      weeklyReviewsEmpty.hidden = false;
      weeklyReviewsList.hidden = true;
      weeklyReviewsList.replaceChildren();
      return;
    }

    weeklyReviewsEmpty.hidden = true;
    weeklyReviewsList.hidden = false;

    const fragment = document.createDocumentFragment();
    for (const review of weeklyReviews) {
      const card = document.createElement("article");
      card.className = "weekly-review-item";
      card.dataset.weekStart = review.week_start;
      card.dataset.outdated = String(Boolean(review.outdated));

      const header = document.createElement("div");
      header.className = "weekly-review-header";

      const badges = document.createElement("div");
      badges.className = "weekly-review-badges";

      const interpretationBadge = document.createElement("span");
      interpretationBadge.className = "weekly-review-badge";
      interpretationBadge.textContent = review.interpretation_label || "Model interpretation";
      badges.appendChild(interpretationBadge);

      if (review.outdated) {
        const outdatedBadge = document.createElement("span");
        outdatedBadge.className = "weekly-review-outdated-badge";
        outdatedBadge.textContent = "Outdated · Source Entries changed";
        badges.appendChild(outdatedBadge);
      }

      const range = document.createElement("p");
      range.className = "weekly-review-range";
      const entryLabel = review.source_entry_count === 1 ? "1 Entry" : `${review.source_entry_count} Entries`;
      range.textContent = `${formatWeekRange(review.week_start, review.week_end)} · ${entryLabel}`;

      header.append(badges, range);

      const title = document.createElement("h2");
      title.className = "weekly-review-title";
      title.textContent = review.title;

      const overview = document.createElement("p");
      overview.className = "weekly-review-overview";
      overview.textContent = review.overview;

      card.append(header, title, overview);

      if (Array.isArray(review.themes) && review.themes.length) {
        const themesSection = document.createElement("div");
        themesSection.className = "weekly-review-subsection";
        const themesHeading = document.createElement("p");
        themesHeading.className = "eyebrow";
        themesHeading.textContent = "Themes";
        const themesList = document.createElement("ul");
        themesList.className = "draft-tags";
        for (const theme of review.themes) {
          const item = document.createElement("li");
          item.textContent = theme;
          themesList.appendChild(item);
        }
        themesSection.append(themesHeading, themesList);
        card.appendChild(themesSection);
      }

      if (Array.isArray(review.highlights) && review.highlights.length) {
        const highlightsSection = document.createElement("div");
        highlightsSection.className = "weekly-review-subsection";
        const highlightsHeading = document.createElement("p");
        highlightsHeading.className = "eyebrow";
        highlightsHeading.textContent = "Highlights";
        const highlightsList = document.createElement("ul");
        highlightsList.className = "weekly-review-bullets";
        for (const highlight of review.highlights) {
          const item = document.createElement("li");
          item.textContent = highlight;
          highlightsList.appendChild(item);
        }
        highlightsSection.append(highlightsHeading, highlightsList);
        card.appendChild(highlightsSection);
      }

      if (Array.isArray(review.open_threads) && review.open_threads.length) {
        const threadsSection = document.createElement("div");
        threadsSection.className = "weekly-review-subsection";
        const threadsHeading = document.createElement("p");
        threadsHeading.className = "eyebrow";
        threadsHeading.textContent = "Open threads";
        const threadsList = document.createElement("ul");
        threadsList.className = "weekly-review-bullets";
        for (const thread of review.open_threads) {
          const item = document.createElement("li");
          item.textContent = thread;
          threadsList.appendChild(item);
        }
        threadsSection.append(threadsHeading, threadsList);
        card.appendChild(threadsSection);
      }

      const actions = document.createElement("div");
      actions.className = "weekly-review-actions";

      const regenerateButton = document.createElement("button");
      regenerateButton.type = "button";
      regenerateButton.className = "text-button weekly-review-regenerate-button";
      regenerateButton.textContent = "Regenerate";
      regenerateButton.disabled = weeklyReviewsBusy;

      const deleteButton = document.createElement("button");
      deleteButton.type = "button";
      deleteButton.className = "danger-text-button weekly-review-delete-button";
      deleteButton.textContent = "Delete review";
      deleteButton.disabled = weeklyReviewsBusy;

      actions.append(regenerateButton, deleteButton);

      const regenConfirmPanel = document.createElement("div");
      regenConfirmPanel.className = "weekly-review-confirm-panel weekly-review-regen-confirm";
      regenConfirmPanel.hidden = true;
      const regenCopy = document.createElement("p");
      regenCopy.textContent = "Regenerate this Weekly Review? This replaces the current model interpretation with a newly generated one from this week's Entries.";
      const regenConfirmActions = document.createElement("div");
      regenConfirmActions.className = "weekly-review-confirm-actions";
      const confirmRegenButton = document.createElement("button");
      confirmRegenButton.type = "button";
      confirmRegenButton.className = "primary-button weekly-review-confirm-regenerate-button";
      confirmRegenButton.textContent = "Confirm regenerate";
      const cancelRegenButton = document.createElement("button");
      cancelRegenButton.type = "button";
      cancelRegenButton.className = "text-button";
      cancelRegenButton.textContent = "Cancel";
      regenConfirmActions.append(confirmRegenButton, cancelRegenButton);
      regenConfirmPanel.append(regenCopy, regenConfirmActions);

      const deleteConfirmPanel = document.createElement("div");
      deleteConfirmPanel.className = "weekly-review-confirm-panel weekly-review-delete-confirm";
      deleteConfirmPanel.hidden = true;
      const deleteCopy = document.createElement("p");
      deleteCopy.textContent = "Delete this Weekly Review? Its JSON file will be moved to trash and will not be regenerated automatically.";
      const deleteConfirmActions = document.createElement("div");
      deleteConfirmActions.className = "weekly-review-confirm-actions";
      const confirmDeleteReviewButton = document.createElement("button");
      confirmDeleteReviewButton.type = "button";
      confirmDeleteReviewButton.className = "danger-button weekly-review-confirm-delete-button";
      confirmDeleteReviewButton.textContent = "Confirm delete";
      const cancelDeleteReviewButton = document.createElement("button");
      cancelDeleteReviewButton.type = "button";
      cancelDeleteReviewButton.className = "text-button";
      cancelDeleteReviewButton.textContent = "Cancel";
      deleteConfirmActions.append(confirmDeleteReviewButton, cancelDeleteReviewButton);
      deleteConfirmPanel.append(deleteCopy, deleteConfirmActions);

      regenerateButton.addEventListener("click", () => {
        deleteConfirmPanel.hidden = true;
        regenConfirmPanel.hidden = false;
      });
      cancelRegenButton.addEventListener("click", () => {
        regenConfirmPanel.hidden = true;
      });
      confirmRegenButton.addEventListener("click", () => {
        regenerateWeeklyReview(review.week_start);
      });

      deleteButton.addEventListener("click", () => {
        regenConfirmPanel.hidden = true;
        deleteConfirmPanel.hidden = false;
      });
      cancelDeleteReviewButton.addEventListener("click", () => {
        deleteConfirmPanel.hidden = true;
      });
      confirmDeleteReviewButton.addEventListener("click", () => {
        deleteWeeklyReview(review.week_start);
      });

      card.append(actions, regenConfirmPanel, deleteConfirmPanel);
      fragment.appendChild(card);
    }

    weeklyReviewsList.replaceChildren(fragment);
  }

  async function syncWeeklyReviews({ silent = false } = {}) {
    const requestToken = ++weeklyReviewsRequestToken;
    if (!silent) {
      setStatusMessage(weeklyReviewsStatus, "Checking completed weeks…");
    }
    try {
      const response = await fetch("/weekly-reviews/sync", {
        method: "POST",
        headers: { Accept: "application/json" },
      });
      const result = await response.json();
      if (!response.ok) {
        throw new Error(formatApiError(result, `Could not sync Weekly Reviews (HTTP ${response.status}).`));
      }
      if (requestToken !== weeklyReviewsRequestToken) {
        return;
      }
      weeklyReviewsEnabled = Boolean(result.enabled);
      weeklyReviews = Array.isArray(result.reviews) ? result.reviews : [];
      renderWeeklyReviews();
      if (result.error) {
        setStatusMessage(weeklyReviewsStatus, result.error, true);
      } else if (!silent) {
        setStatusMessage(weeklyReviewsStatus, "");
      }
    } catch (error) {
      if (requestToken !== weeklyReviewsRequestToken) {
        return;
      }
      if (!silent) {
        setStatusMessage(
          weeklyReviewsStatus,
          error.message || "Could not load Weekly Reviews.",
          true,
        );
      }
    }
  }

  async function loadWeeklyReviews() {
    const requestToken = ++weeklyReviewsRequestToken;
    setStatusMessage(weeklyReviewsStatus, "Loading Weekly Reviews…");
    try {
      const response = await fetch("/weekly-reviews", {
        headers: { Accept: "application/json" },
      });
      const result = await response.json();
      if (!response.ok) {
        throw new Error(formatApiError(result, `Could not load Weekly Reviews (HTTP ${response.status}).`));
      }
      if (requestToken !== weeklyReviewsRequestToken) {
        return;
      }
      weeklyReviewsEnabled = Boolean(result.enabled);
      weeklyReviews = Array.isArray(result.reviews) ? result.reviews : [];
      renderWeeklyReviews();
      setStatusMessage(weeklyReviewsStatus, "");
    } catch (error) {
      if (requestToken !== weeklyReviewsRequestToken) {
        return;
      }
      setStatusMessage(
        weeklyReviewsStatus,
        error.message || "Could not load Weekly Reviews.",
        true,
      );
    }
  }

  async function toggleWeeklyReviews() {
    if (weeklyReviewsBusy) {
      return;
    }
    const desired = weeklyReviewsToggle.checked;
    weeklyReviewsBusy = true;
    renderWeeklyReviews();
    setStatusMessage(
      weeklyReviewsStatus,
      desired ? "Enabling Weekly Reviews…" : "Disabling Weekly Reviews…",
    );
    try {
      const response = await fetch("/weekly-reviews/settings", {
        method: "PUT",
        headers: { "Content-Type": "application/json", Accept: "application/json" },
        body: JSON.stringify({ enabled: desired }),
      });
      const result = await response.json();
      if (!response.ok) {
        throw new Error(formatApiError(result, `Could not update Weekly Reviews setting (HTTP ${response.status}).`));
      }
      weeklyReviewsEnabled = Boolean(result.enabled);
      if (weeklyReviewsEnabled) {
        weeklyReviewsBusy = false;
        await syncWeeklyReviews();
        return;
      }
      weeklyReviews = [];
      setStatusMessage(weeklyReviewsStatus, "");
    } catch (error) {
      weeklyReviewsToggle.checked = weeklyReviewsEnabled;
      setStatusMessage(
        weeklyReviewsStatus,
        error.message || "Could not update Weekly Reviews setting.",
        true,
      );
    } finally {
      weeklyReviewsBusy = false;
      renderWeeklyReviews();
    }
  }

  async function regenerateWeeklyReview(weekStart) {
    if (weeklyReviewsBusy) {
      return;
    }
    weeklyReviewsBusy = true;
    renderWeeklyReviews();
    setStatusMessage(weeklyReviewsStatus, "Regenerating Weekly Review…");
    try {
      const response = await fetch(`/weekly-reviews/${encodeURIComponent(weekStart)}/regenerate`, {
        method: "POST",
        headers: { "Content-Type": "application/json", Accept: "application/json" },
        body: JSON.stringify({ confirmed: true }),
      });
      const result = await response.json();
      if (!response.ok) {
        throw new Error(formatApiError(result, `Could not regenerate Weekly Review (HTTP ${response.status}).`));
      }
      weeklyReviews = weeklyReviews.map((item) => (item.week_start === weekStart ? result : item));
      setStatusMessage(weeklyReviewsStatus, "Weekly Review regenerated.");
    } catch (error) {
      setStatusMessage(
        weeklyReviewsStatus,
        error.message || "Could not regenerate Weekly Review.",
        true,
      );
    } finally {
      weeklyReviewsBusy = false;
      renderWeeklyReviews();
    }
  }

  async function deleteWeeklyReview(weekStart) {
    if (weeklyReviewsBusy) {
      return;
    }
    weeklyReviewsBusy = true;
    renderWeeklyReviews();
    setStatusMessage(weeklyReviewsStatus, "Deleting Weekly Review…");
    try {
      const response = await fetch(`/weekly-reviews/${encodeURIComponent(weekStart)}`, {
        method: "DELETE",
        headers: { Accept: "application/json" },
      });
      const result = await response.json();
      if (!response.ok) {
        throw new Error(formatApiError(result, `Could not delete Weekly Review (HTTP ${response.status}).`));
      }
      weeklyReviews = weeklyReviews.filter((item) => item.week_start !== weekStart);
      setStatusMessage(weeklyReviewsStatus, "Weekly Review deleted.");
    } catch (error) {
      setStatusMessage(
        weeklyReviewsStatus,
        error.message || "Could not delete Weekly Review.",
        true,
      );
    } finally {
      weeklyReviewsBusy = false;
      renderWeeklyReviews();
    }
  }

  function showWeeklyReviewsView() {
    if (clientMode === "phone") {
      return;
    }
    resetDetailViewState();
    recordView.hidden = true;
    entryDetailView.hidden = true;
    insightsView.hidden = true;
    lanSettingsView.hidden = true;
    insightsButton.setAttribute("aria-pressed", "false");
    lanSettingsButton.setAttribute("aria-pressed", "false");
    weeklyReviewsView.hidden = false;
    weeklyReviewsButton.setAttribute("aria-pressed", "true");
    updateSidebarSelection();
    loadWeeklyReviews();
  }

  weeklyReviewsButton.addEventListener("click", showWeeklyReviewsView);
  weeklyReviewsBackButton.addEventListener("click", showRecordView);
  weeklyReviewsToggle.addEventListener("change", toggleWeeklyReviews);
  lanSettingsButton.addEventListener("click", showLanSettingsView);
  lanBackButton.addEventListener("click", showRecordView);
  lanPasswordForm.addEventListener("submit", submitLanPassword);
  lanRevokeSessionsButton.addEventListener("click", revokeAllPhoneSessions);
  phoneLoginForm.addEventListener("submit", submitPhoneLogin);
  phoneSignoutButton.addEventListener("click", signOutPhone);
  window.addEventListener("online", syncPhoneConnectivity);
  window.addEventListener("offline", syncPhoneConnectivity);

  resizeWaveform();
  renderPromptPicker();
  updateControls();
  initializeSession();
})();

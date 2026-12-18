/**
 * Mobile-viewport headless browser (CDP) acceptance test for the embedded iOS PWA.
 *
 * Spawns the real compiled Rust `nightly-journal-server` binary against an isolated
 * temporary journals directory, connects headless Chrome/Edge via Chrome DevTools
 * Protocol at an iPhone viewport (390x844), and verifies:
 *  - iOS PWA manifest, Apple meta tags, touch icons, and bottom tab bar
 *  - Archive browsing grouped by Journal Day (respecting DAY_BOUNDARY_HOUR)
 *  - Searching and filtering by text, Mood, and Tag
 *  - Viewing an Entry and editing derived fields while keeping Transcript immutable
 *    and preserving the ADR-0001 filename on disk
 *  - Deleting an Entry (moved to .trash)
 *  - "Laptop offline" banner with zero browser storage persistence when server stops
 */

import test from "node:test";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import crypto from "node:crypto";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const SERVER_DIR = path.resolve(__dirname, "..");

// Chrome may briefly hold files open after termination on Windows.
async function removeTestProfile(tempRoot) {
  await fs.promises.rm(tempRoot, { recursive: true, force: true, maxRetries: 8, retryDelay: 150 });
}

function findBrowser() {
  const candidates = [
    process.env.CHROME_PATH,
    "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
    "C:\\Program Files (x86)\\Google\\Chrome\\Application\\chrome.exe",
    "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe",
    "C:\\Program Files\\Microsoft\\Edge\\Application\\msedge.exe",
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "/usr/bin/google-chrome",
    "/usr/bin/chromium",
    "/usr/bin/chromium-browser",
  ].filter(Boolean);

  for (const candidate of candidates) {
    if (fs.existsSync(candidate)) {
      return candidate;
    }
  }
  return null;
}

function findServerBinary() {
  const ext = process.platform === "win32" ? ".exe" : "";
  const binPath = path.join(SERVER_DIR, "target", "debug", `nightly-journal-server${ext}`);
  if (!fs.existsSync(binPath)) {
    throw new Error(
      `Compiled Rust binary not found at ${binPath}. Run 'cargo build --manifest-path server/Cargo.toml' first.`
    );
  }
  return binPath;
}

function getFreePort() {
  return new Promise((resolve, reject) => {
    const server = net.createServer();
    server.listen(0, "127.0.0.1", () => {
      const { port } = server.address();
      server.close(() => resolve(port));
    });
    server.on("error", reject);
  });
}

/** Polls a Node-side `predicate` until it returns truthy, or throws after `timeoutMs`. */
async function waitUntil(predicate, description, timeoutMs = 5000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (predicate()) return;
    await new Promise((r) => setTimeout(r, 25));
  }
  throw new Error(`Timed out waiting for ${description}`);
}

async function waitForHttp(url, timeoutMs = 15000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      const res = await fetch(url);
      if (res.ok) return res;
    } catch {
      // retry
    }
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error(`Timed out waiting for ${url}`);
}

class CDPClient {
  constructor(wsUrl) {
    this.wsUrl = wsUrl;
    this.nextId = 0;
    this.pending = new Map();
    this.eventWaiters = [];
    this.eventListeners = [];
  }

  /** Calls `handler(params)` for every CDP event named `method`. */
  on(method, handler) {
    this.eventListeners.push({ method, handler });
  }

  /** Resolves with the params of the next CDP event named `method`. */
  waitForEvent(method, timeoutMs = 10000) {
    return new Promise((resolve, reject) => {
      const waiter = {
        method,
        resolve: (params) => {
          clearTimeout(timer);
          resolve(params);
        },
      };
      const timer = setTimeout(() => {
        const idx = this.eventWaiters.indexOf(waiter);
        if (idx !== -1) {
          this.eventWaiters.splice(idx, 1);
          reject(new Error(`Timed out waiting for CDP event: ${method}`));
        }
      }, timeoutMs);
      this.eventWaiters.push(waiter);
    });
  }

  async connect() {
    this.ws = new WebSocket(this.wsUrl);
    await new Promise((resolve, reject) => {
      this.ws.addEventListener("open", resolve, { once: true });
      this.ws.addEventListener("error", reject, { once: true });
    });
    this.ws.addEventListener("message", (event) => {
      const msg = JSON.parse(event.data);
      if (msg.id && this.pending.has(msg.id)) {
        const { resolve, reject } = this.pending.get(msg.id);
        this.pending.delete(msg.id);
        if (msg.error) {
          reject(new Error(`CDP error: ${JSON.stringify(msg.error)}`));
        } else {
          resolve(msg.result);
        }
      } else if (msg.method) {
        for (const listener of this.eventListeners) {
          if (listener.method === msg.method) listener.handler(msg.params);
        }
        const idx = this.eventWaiters.findIndex((w) => w.method === msg.method);
        if (idx !== -1) {
          const [waiter] = this.eventWaiters.splice(idx, 1);
          waiter.resolve(msg.params);
        }
      }
    });
    await this.send("Page.enable");
    await this.send("Runtime.enable");
  }

  send(method, params = {}) {
    const id = ++this.nextId;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.ws.send(JSON.stringify({ id, method, params }));
    });
  }

  async eval(expression) {
    const result = await this.send("Runtime.evaluate", {
      expression,
      awaitPromise: true,
      returnByValue: true,
    });
    if (result.exceptionDetails) {
      throw new Error(
        `Browser JS exception: ${JSON.stringify(result.exceptionDetails)}`
      );
    }
    return result.result?.value;
  }

  async waitFor(expression, timeoutMs = 10000) {
    const deadline = Date.now() + timeoutMs;
    while (Date.now() < deadline) {
      const val = await this.eval(expression);
      if (val) return val;
      await new Promise((r) => setTimeout(r, 75));
    }
    throw new Error(`Timed out waiting for condition: ${expression}`);
  }

  close() {
    if (this.ws) {
      this.ws.close();
    }
  }
}

/**
 * Browser expression: true when the element with `id` is actually laid out on screen
 * (computed `display` is not `none` on it or any ancestor). Checks what the Author
 * sees, not just the DOM `hidden` attribute, which class-level `display` rules can override.
 */
function isRenderedExpr(id) {
  return `(() => {
    const el = document.getElementById(${JSON.stringify(id)});
    return Boolean(el) && getComputedStyle(el).display !== 'none' && el.getClientRects().length > 0;
  })()`;
}

/**
 * Asserts the visible inline confirmation bar matching `selector` fits a phone screen:
 * nothing pokes past the bar, its parent or the viewport; button labels stay on one line;
 * the copy isn't squeezed into a narrow column; and the bar's tint matches the colour of
 * its own confirm button (danger for trash, accent for non-destructive actions).
 */
async function assertConfirmBarFits(cdp, selector) {
  const layout = await cdp.eval(`(() => {
    const bar = document.querySelector(${JSON.stringify(selector)});
    const barRect = bar.getBoundingClientRect();
    const parentRect = bar.parentElement.getBoundingClientRect();
    const lineCount = (el) => {
      const range = document.createRange();
      range.selectNodeContents(el);
      return new Set(Array.from(range.getClientRects()).map((r) => Math.round(r.top))).size;
    };
    const rgbOf = (color) => color.match(/\\d+/g).slice(0, 3).join(',');
    return {
      overflowPx: Math.max(0, ...[
        barRect.right - parentRect.right,
        parentRect.left - barRect.left,
        barRect.right - window.innerWidth,
        bar.scrollWidth - bar.clientWidth,
        ...Array.from(bar.querySelectorAll('*')).map((el) => el.getBoundingClientRect().right - barRect.right),
      ].map((n) => Math.round(n))),
      wrappedButtons: Array.from(bar.querySelectorAll('button')).filter((b) => lineCount(b) > 1).map((b) => b.textContent),
      copyLines: lineCount(bar.querySelector('.confirm-bar-copy')),
      barTone: rgbOf(getComputedStyle(bar).borderTopColor),
      confirmButtonTone: rgbOf(getComputedStyle(bar.querySelector('.confirm-bar-actions button')).backgroundColor),
    };
  })()`);
  assert.equal(layout.overflowPx, 0, `${selector} overflows at 390x844`);
  assert.deepEqual(layout.wrappedButtons, [], `${selector} button labels wrap`);
  assert.ok(layout.copyLines <= 2, `${selector} copy is squeezed onto ${layout.copyLines} lines`);
  assert.equal(layout.barTone, layout.confirmButtonTone, `${selector} tint must match its confirm button`);
  return layout;
}

/** Browser expression: ids/classes of `[hidden]` elements whose computed display is not `none`. */
const LEAKED_HIDDEN_ELEMENTS_EXPR = `Array.from(document.querySelectorAll('[hidden]'))
  .filter((el) => getComputedStyle(el).display !== 'none')
  .map((el) => el.id || el.className || el.tagName)`;

/** Browser expression: the current values of the Entry Detail edit form inputs. */
const READ_EDIT_FORM_EXPR = `(() => ({
  title: document.getElementById('edit-title').value,
  mood: document.getElementById('edit-mood').value,
  tags: document.getElementById('edit-tags').value,
  summary: document.getElementById('edit-summary').value,
  actionItems: document.getElementById('edit-action-items').value,
}))()`;

/**
 * Browser expression: rendered geometry of the Mood & Valence chart — SVG size, the smallest
 * point hit area and visible dot, the gap between the leftmost dot and the "−1" axis label,
 * the axis label font size, and the Insights card heading (eyebrow) font size for comparison.
 */
const MOOD_CHART_GEOMETRY_EXPR = `(() => {
  const svg = document.querySelector('.mood-chart-svg');
  const svgRect = svg.getBoundingClientRect();
  const points = Array.from(svg.querySelectorAll('.mood-chart-point'));
  const dots = points.map((p) => (p.querySelector('.mood-chart-dot') || p).getBoundingClientRect());
  const hits = points.map((p) => p.getBoundingClientRect());
  const minusLabel = Array.from(svg.querySelectorAll('.mood-chart-axis-label')).find((t) => t.textContent === '−1');
  const leftmostDot = dots.reduce((a, b) => (b.left < a.left ? b : a));
  const scale = svgRect.width / svg.viewBox.baseVal.width || 1;
  const firstDot = svg.querySelector('.mood-chart-dot') || points[0];
  return {
    svgWidth: Math.round(svgRect.width),
    svgHeight: Math.round(svgRect.height),
    minHitPx: Math.round(Math.min(...hits.map((r) => Math.min(r.width, r.height)))),
    maxDotPx: Math.round(Math.max(...dots.map((r) => r.width))),
    labelGapPx: Math.round(leftmostDot.left - minusLabel.getBoundingClientRect().right),
    dotStrokePx: parseFloat(getComputedStyle(firstDot).strokeWidth) * scale,
    axisFontPx: parseFloat(getComputedStyle(minusLabel).fontSize) * scale,
    headingFontPx: parseFloat(getComputedStyle(document.querySelector('#insights-mood-section .eyebrow')).fontSize),
  };
})()`;

function writeEntryFixture(journalsDir, { createdAt, title, summary, mood, tags, actionItems, transcript }) {
  const id = crypto.randomUUID();
  const shortId = id.slice(0, 8);
  const utcDate = createdAt.toISOString().slice(0, 10);
  const slug = title.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "") || "entry";
  const filename = `${utcDate}_${slug}_${shortId}.json`;
  const payload = {
    id,
    created_at: createdAt.toISOString(),
    edited_at: null,
    title,
    summary,
    mood,
    tags,
    action_items: actionItems || [],
    raw_transcript: transcript,
    audio_duration_seconds: 28.5,
    prompt: "What moment from today is still lingering with you?",
  };
  fs.writeFileSync(
    path.join(journalsDir, filename),
    JSON.stringify(payload, null, 2) + "\n",
    "utf8"
  );
  return { id, filename };
}

test("iOS PWA mobile acceptance: archive, search, edit, delete, and laptop offline state", async (t) => {
  const browserPath = findBrowser();
  if (!browserPath) {
    t.skip("No Chrome/Edge browser found on this machine.");
    return;
  }

  const serverBin = findServerBinary();
  const tempRoot = fs.mkdtempSync(path.join(os.tmpdir(), "nightly-pwa-test-"));
  const journalsDir = path.join(tempRoot, "journals");
  const chromeProfileDir = path.join(tempRoot, "chrome-profile");
  fs.mkdirSync(journalsDir, { recursive: true });
  fs.mkdirSync(chromeProfileDir, { recursive: true });

  // Local 2026-05-10 02:30 -> belongs to Journal Day 2026-05-09 under DAY_BOUNDARY_HOUR=4
  const lateNightLocal = new Date(2026, 4, 10, 2, 30, 0);
  const eveningLocal = new Date(2026, 4, 10, 21, 15, 0);
  const earlierLocal = new Date(2026, 4, 8, 22, 0, 0);

  const entryLate = writeEntryFixture(journalsDir, {
    createdAt: lateNightLocal,
    title: "Late Night Stroll",
    summary: "Walked under the streetlights after midnight and felt calm.",
    mood: "reflective",
    tags: ["walk", "night", "calm"],
    actionItems: ["Sleep earlier tomorrow"],
    transcript: "Verbatim late night transcript that must remain immutable.",
  });

  const entryWork = writeEntryFixture(journalsDir, {
    createdAt: eveningLocal,
    title: "Release Deadline Prep",
    summary: "Finished the final checklist for the sprint release.",
    mood: "anxious",
    tags: ["work", "release", "focus"],
    actionItems: ["Review deploy logs"],
    transcript: "Busy day wrapping up the release.",
  });

  writeEntryFixture(journalsDir, {
    createdAt: earlierLocal,
    title: "Quiet Morning Coffee",
    summary: "Enjoyed a slow cup of coffee on the porch.",
    mood: "grateful",
    tags: ["coffee", "walk", "morning"],
    actionItems: [],
    transcript: "Simple peaceful morning.",
  });

  const serverPort = await getFreePort();
  const cdpPort = await getFreePort();
  const baseUrl = `http://127.0.0.1:${serverPort}`;

  let serverProc = spawn(serverBin, [], {
    env: {
      ...process.env,
      JOURNALS_DIR: journalsDir,
      BACKEND_HOST: "127.0.0.1",
      BACKEND_PORT: String(serverPort),
      DAY_BOUNDARY_HOUR: "4",
      TLS_ENABLED: "false",
      MDNS_ENABLED: "false",
      TRAY_ENABLED: "false",
    },
    stdio: "ignore",
  });

  let chromeProc = null;
  let cdp = null;

  try {
    await waitForHttp(`${baseUrl}/health`);

    chromeProc = spawn(
      browserPath,
      [
        "--headless=new",
        `--remote-debugging-port=${cdpPort}`,
        `--user-data-dir=${chromeProfileDir}`,
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-gpu",
        "about:blank",
      ],
      { stdio: "ignore" }
    );

    const targetsRes = await waitForHttp(`http://127.0.0.1:${cdpPort}/json/list`);
    const targets = await targetsRes.json();
    const pageTarget = targets.find((item) => item.type === "page");
    assert.ok(pageTarget?.webSocketDebuggerUrl, "Expected a CDP page target");

    cdp = new CDPClient(pageTarget.webSocketDebuggerUrl);
    await cdp.connect();

    // Emulate iPhone 14 mobile viewport (390x844)
    await cdp.send("Emulation.setDeviceMetricsOverride", {
      width: 390,
      height: 844,
      deviceScaleFactor: 3,
      mobile: true,
    });

    // Record every failed request and console/log error during the initial PWA load
    const loadErrors = [];
    cdp.on("Network.responseReceived", ({ response }) => {
      if (response.status >= 400) loadErrors.push(`HTTP ${response.status} ${response.url}`);
    });
    cdp.on("Log.entryAdded", ({ entry }) => {
      if (entry.level === "error") loadErrors.push(`log: ${entry.text} ${entry.url || ""}`);
    });
    cdp.on("Runtime.consoleAPICalled", ({ type, args }) => {
      if (type === "error") loadErrors.push(`console: ${args.map((a) => a.value).join(" ")}`);
    });
    await cdp.send("Network.enable");
    await cdp.send("Log.enable");

    await cdp.send("Page.navigate", { url: `${baseUrl}/` });

    // Wait for Entries to load into the archive list
    await cdp.waitFor("document.querySelectorAll('.entry-card').length === 3");

    // 0. Clean load: no 404s (e.g. /favicon.ico) and no console errors. Favicon requests
    // happen after load, so allow a short settle period.
    await cdp.waitFor("document.readyState === 'complete'");
    await new Promise((r) => setTimeout(r, 750));
    assert.deepEqual(loadErrors, []);
    await cdp.send("Network.disable");
    await cdp.send("Log.disable");

    // 1. Verify iOS PWA meta tags, manifest link, touch icon, and bottom tab bar
    const pwaMeta = await cdp.eval(`(() => ({
      capable: document.querySelector('meta[name="apple-mobile-web-app-capable"]')?.content,
      viewport: document.querySelector('meta[name="viewport"]')?.content,
      manifest: document.querySelector('link[rel="manifest"]')?.getAttribute('href'),
      touchIcon: document.querySelector('link[rel="apple-touch-icon"]')?.getAttribute('href'),
      tabCount: document.querySelectorAll('.bottom-tab-bar .tab-btn').length,
      offlineHidden: document.getElementById('offline-banner').hidden,
    }))()`);
    assert.equal(pwaMeta.capable, "yes");
    assert.ok(pwaMeta.viewport.includes("viewport-fit=cover"));
    assert.equal(pwaMeta.manifest, "/manifest.json");
    assert.equal(pwaMeta.touchIcon, "/icons/apple-touch-icon.png");
    assert.equal(pwaMeta.tabCount, 4);
    assert.equal(pwaMeta.offlineHidden, true);

    // 2. Verify Journal Day grouping respects DAY_BOUNDARY_HOUR=4
    const dayGroups = await cdp.eval(`
      Array.from(document.querySelectorAll('.day-group')).map(g => ({
        day: g.dataset.journalDay,
        titles: Array.from(g.querySelectorAll('.entry-card-title')).map(el => el.textContent)
      }))
    `);
    assert.deepEqual(dayGroups, [
      { day: "2026-05-10", titles: ["Release Deadline Prep"] },
      { day: "2026-05-09", titles: ["Late Night Stroll"] },
      { day: "2026-05-08", titles: ["Quiet Morning Coffee"] },
    ]);

    // 3. Search by text, Mood, and Tag
    await cdp.eval(`(() => {
      const input = document.getElementById('search-input');
      input.value = 'streetlights';
      input.dispatchEvent(new Event('input', { bubbles: true }));
    })()`);
    await cdp.waitFor("document.querySelectorAll('.entry-card').length === 1");
    assert.equal(
      await cdp.eval("document.querySelector('.entry-card-title').textContent"),
      "Late Night Stroll"
    );

    await cdp.eval("document.getElementById('clear-filters-btn').click()");
    await cdp.waitFor("document.querySelectorAll('.entry-card').length === 3");

    await cdp.eval("document.querySelector('[data-mood=\"anxious\"]').click()");
    await cdp.waitFor("document.querySelectorAll('.entry-card').length === 1");
    assert.equal(
      await cdp.eval("document.querySelector('.entry-card-title').textContent"),
      "Release Deadline Prep"
    );

    await cdp.eval("document.getElementById('clear-filters-btn').click()");
    await cdp.waitFor("document.querySelectorAll('.entry-card').length === 3");

    await cdp.eval("document.querySelector('[data-tag=\"walk\"]').click()");
    await cdp.waitFor("document.querySelectorAll('.entry-card').length === 2");

    await cdp.eval("document.getElementById('clear-filters-btn').click()");
    await cdp.waitFor("document.querySelectorAll('.entry-card').length === 3");

    // 3b. Clearing the search and immediately tapping a Mood chip issues a single request
    // for the live search text + filter, and a slower earlier search response can't win.
    const pausedEntryRequests = [];
    cdp.on("Fetch.requestPaused", ({ requestId, request }) => {
      pausedEntryRequests.push({ requestId, query: new URL(request.url).search });
    });
    await cdp.send("Fetch.enable", { patterns: [{ urlPattern: "*/entries?*", requestStage: "Request" }] });

    await cdp.eval(`(() => {
      const input = document.getElementById('search-input');
      input.value = 'streetlights';
      input.dispatchEvent(new Event('input', { bubbles: true }));
    })()`);
    await waitUntil(() => pausedEntryRequests.length > 0, "the debounced search request");
    assert.deepEqual(pausedEntryRequests.map((r) => r.query), ["?q=streetlights"]);
    const staleSearchRequest = pausedEntryRequests.shift();

    await cdp.eval(`(() => {
      const input = document.getElementById('search-input');
      input.value = 'stre';
      input.dispatchEvent(new Event('input', { bubbles: true }));
      input.value = '';
      input.dispatchEvent(new Event('input', { bubbles: true }));
      document.querySelector('[data-mood="anxious"]').click();
    })()`);
    // Wait well past the search debounce so any late debounced request would be caught
    await new Promise((r) => setTimeout(r, 500));
    assert.deepEqual(pausedEntryRequests.map((r) => r.query), ["?mood=anxious"]);

    // Release the filter response first, then the earlier search response last
    for (const { requestId } of pausedEntryRequests.splice(0)) {
      await cdp.send("Fetch.continueRequest", { requestId });
    }
    await cdp.waitFor("document.querySelectorAll('.entry-card').length === 1");
    await cdp.send("Fetch.continueRequest", { requestId: staleSearchRequest.requestId });
    await new Promise((r) => setTimeout(r, 300));
    assert.deepEqual(
      await cdp.eval("Array.from(document.querySelectorAll('.entry-card-title')).map((el) => el.textContent)"),
      ["Release Deadline Prep"]
    );

    // The same holds for Tag chips: editing the search then tapping a Tag sends one live request
    await cdp.eval(`(() => {
      document.querySelector('[data-mood="anxious"]').click();
      const input = document.getElementById('search-input');
      input.value = 'coffee';
      input.dispatchEvent(new Event('input', { bubbles: true }));
      document.querySelector('[data-tag="walk"]').click();
    })()`);
    await new Promise((r) => setTimeout(r, 500));
    // One request for deselecting the Mood chip, one for the Tag tap, and no debounced extra.
    assert.deepEqual(pausedEntryRequests.map((r) => r.query), ["", "?q=coffee&tag=walk"]);
    for (const { requestId } of pausedEntryRequests.splice(0)) {
      await cdp.send("Fetch.continueRequest", { requestId });
    }
    await cdp.send("Fetch.disable");
    await cdp.waitFor(
      "Array.from(document.querySelectorAll('.entry-card-title')).map((el) => el.textContent).join() === 'Quiet Morning Coffee'"
    );

    await cdp.eval("document.getElementById('clear-filters-btn').click()");
    await cdp.waitFor("document.querySelectorAll('.entry-card').length === 3");

    // Hold two earlier selections until the latest Entry is being edited.
    await cdp.eval(`(() => {
      const original = window.fetch;
      const releases = [];
      window.fetch = async (...args) => {
        if (!String(args[0]).endsWith('/entries/${entryWork.id}')) return original(...args);
        const fail = releases.length > 0;
        await new Promise(resolve => releases.push(resolve));
        // Simulate a response already in flight, even if the client aborts.
        return fail ? Response.json({detail: 'Stale failure'}, {status: 500}) : original(args[0]);
      };
      window.releaseSelections = () => {
        window.fetch = original;
        releases.forEach(resolve => resolve());
      };
      const earlier = document.querySelector('.entry-card[data-entry-id="${entryWork.id}"]');
      earlier.click();
      earlier.click();
    })()`);

    // 4. Open Entry detail, verify immutable Transcript, edit derived fields
    await cdp.eval(`document.querySelector('[data-entry-id="${entryLate.id}"]').click()`);
    await cdp.waitFor("!document.getElementById('entry-detail-view').hidden");
    assert.equal(
      await cdp.eval("document.getElementById('detail-transcript').textContent"),
      "Verbatim late night transcript that must remain immutable."
    );
    assert.equal(
      await cdp.eval(isRenderedExpr("detail-edit-form")),
      false,
      "Entry edit form must not be rendered in read mode"
    );
    assert.deepEqual(await cdp.eval(LEAKED_HIDDEN_ELEMENTS_EXPR), []);

    await cdp.eval("document.getElementById('detail-edit-btn').click()");
    await cdp.waitFor("!document.getElementById('detail-edit-form').hidden");
    assert.equal(await cdp.eval(isRenderedExpr("detail-edit-form")), true);
    assert.equal(
      await cdp.eval(isRenderedExpr("detail-read-actions")),
      false,
      "Read-mode actions must not be rendered while editing"
    );

    await cdp.eval(`(() => {
      document.getElementById('edit-title').value = 'Renamed Midnight Walk';
      document.getElementById('edit-mood').value = 'hopeful';
      document.getElementById('edit-tags').value = 'walk, night, clarity';
      document.getElementById('edit-summary').value = 'Updated calm reflection after midnight.';
      document.getElementById('edit-action-items').value = 'Go to bed by 11pm';
      window.releaseSelections();
    })()`);
    await new Promise(resolve => setTimeout(resolve, 500));
    assert.equal(await cdp.eval(isRenderedExpr("detail-edit-form")), true);
    assert.equal(await cdp.eval("document.getElementById('edit-title').value"), "Renamed Midnight Walk");
    assert.equal(await cdp.eval("document.body.textContent.includes('Stale failure')"), false);
    await cdp.eval(`(() => {
      document.getElementById('save-edit-btn').click();
    })()`);

    await cdp.waitFor(
      "!document.getElementById('detail-read-mode').hidden && document.getElementById('detail-title').textContent === 'Renamed Midnight Walk'"
    );
    assert.equal(
      await cdp.eval("document.getElementById('detail-transcript').textContent"),
      "Verbatim late night transcript that must remain immutable."
    );
    assert.equal(
      await cdp.eval("document.getElementById('detail-edited').hidden"),
      false
    );
    // ADR-0001: original filename must still exist unchanged on disk
    assert.ok(fs.existsSync(path.join(journalsDir, entryLate.filename)));

    // 5. Delete an Entry via the UI and verify it moves to .trash
    await cdp.eval("document.getElementById('detail-back-btn').click()");
    await cdp.waitFor("!document.getElementById('archive-view').hidden");

    await cdp.eval(`document.querySelector('[data-entry-id="${entryWork.id}"]').click()`);
    await cdp.waitFor(
      "!document.getElementById('entry-detail-view').hidden && document.getElementById('detail-title').textContent === 'Release Deadline Prep'"
    );

    // Opening another Entry must not carry over the previously edited Entry's values
    assert.equal(await cdp.eval(isRenderedExpr("detail-edit-form")), false);
    // (Mood resets to the form's first option rather than the edited Entry's "hopeful".)
    assert.deepEqual(await cdp.eval(READ_EDIT_FORM_EXPR), {
      title: "",
      mood: "grateful",
      tags: "",
      summary: "",
      actionItems: "",
    });

    await cdp.eval("document.getElementById('detail-edit-btn').click()");
    await cdp.waitFor(isRenderedExpr("detail-edit-form"));
    assert.deepEqual(await cdp.eval(READ_EDIT_FORM_EXPR), {
      title: "Release Deadline Prep",
      mood: "anxious",
      tags: "work, release, focus",
      summary: "Finished the final checklist for the sprint release.",
      actionItems: "Review deploy logs",
    });
    await cdp.eval("document.getElementById('cancel-edit-btn').click()");
    await cdp.waitFor(isRenderedExpr("detail-read-actions"));

    await cdp.eval("document.getElementById('detail-delete-btn').click()");
    await cdp.waitFor("!document.getElementById('delete-confirm-bar').hidden");
    await assertConfirmBarFits(cdp, "#delete-confirm-bar");
    await cdp.eval("document.getElementById('confirm-delete-btn').click()");

    await cdp.waitFor(
      "!document.getElementById('archive-view').hidden && document.querySelectorAll('.entry-card').length === 2"
    );
    assert.ok(!fs.existsSync(path.join(journalsDir, entryWork.filename)));
    assert.ok(fs.existsSync(path.join(journalsDir, ".trash", entryWork.filename)));

    // A second saved Entry on May 9 must appear alongside the post-midnight one.
    const another = writeEntryFixture(path.join(journalsDir, ".trash"), {
      createdAt: new Date(2026, 4, 9, 18), title: "Evening", summary: "Early walk",
      mood: "neutral", tags: ["walk", "town", "home"], transcript: "Outside.",
    });
    await cdp.eval("document.querySelector('#trash summary').click()");
    await cdp.waitFor("document.querySelector('#trash-list button')");
    await cdp.eval("document.querySelector('#trash-list button').click()");
    await cdp.waitFor("document.querySelectorAll('.entry-card').length === 3 && document.querySelectorAll('#trash-list button').length === 1");
    await cdp.eval("document.querySelector('#trash-list button').click()");
    await cdp.waitFor("document.querySelectorAll('.entry-card').length === 4 && !document.querySelector('#trash-list button')");
    assert.ok(fs.existsSync(path.join(journalsDir, another.filename)));

    await cdp.eval("document.querySelector('#calendar summary').click()");
    await cdp.waitFor(`document.querySelector('[data-day="2026-05-09"].saved')`);
    await cdp.eval("document.querySelector('[data-day=\"2026-05-09\"]').click()");
    await cdp.waitFor("document.querySelectorAll('.entry-card').length === 2");
    await cdp.eval("for (let i=0; i<8; i++) document.querySelector('#next-month').click()");
    await cdp.waitFor(`document.querySelector('[data-day="2027-01-01"]')`);
    await cdp.eval("document.querySelector('#days button').click()");
    await cdp.waitFor("!document.querySelector('.entry-card')");
    await cdp.eval("document.querySelector('#clear-date').click()");
    await cdp.waitFor("document.querySelectorAll('.entry-card').length === 4");

    // 6. Stop the Rust server and verify "Laptop offline" banner & zero browser storage
    serverProc.kill();
    serverProc = null;
    await new Promise((r) => setTimeout(r, 250));

    // Trigger a normal visible user interaction (tapping a Mood filter chip)
    await cdp.eval("document.querySelector('[data-mood=\"hopeful\"]').click()");
    await cdp.waitFor("!document.getElementById('offline-banner').hidden");

    const offlineState = await cdp.eval(`(async () => ({
      bannerText: document.getElementById('offline-banner').textContent,
      localStorageKeys: localStorage.length,
      sessionStorageKeys: sessionStorage.length,
      indexedDbCount: indexedDB.databases ? (await indexedDB.databases()).length : 0,
      cacheCount: 'caches' in window ? (await caches.keys()).length : 0,
    }))()`);
    assert.ok(offlineState.bannerText.includes("Laptop offline"));
    assert.equal(offlineState.localStorageKeys, 0);
    assert.equal(offlineState.sessionStorageKeys, 0);
    assert.equal(offlineState.indexedDbCount, 0);
    assert.equal(offlineState.cacheCount, 0);
  } finally {
    if (cdp) cdp.close();
    if (chromeProc) chromeProc.kill();
    if (serverProc) serverProc.kill();
    await removeTestProfile(tempRoot);
  }
});

function startMockHttpServer(handler) {
  return new Promise((resolve, reject) => {
    const server = http.createServer(handler);
    server.listen(0, "127.0.0.1", () => {
      const { port } = server.address();
      resolve({ server, url: `http://127.0.0.1:${port}` });
    });
    server.on("error", reject);
  });
}

test("iOS PWA mobile acceptance: record, retry processing without losing transcript, edit Draft, and save Entry", async (t) => {
  const browserPath = findBrowser();
  if (!browserPath) {
    t.skip("No Chrome/Edge browser found on this machine.");
    return;
  }

  const serverBin = findServerBinary();
  const tempRoot = fs.mkdtempSync(path.join(os.tmpdir(), "nightly-pwa-record-test-"));
  const journalsDir = path.join(tempRoot, "journals");
  const chromeProfileDir = path.join(tempRoot, "chrome-profile");
  fs.mkdirSync(journalsDir, { recursive: true });
  fs.mkdirSync(chromeProfileDir, { recursive: true });

  let llamaAvailable = false;
  let lastLlamaRequest;
  const mockTranscript = "I wrapped up the sidecar supervision work tonight and feel relieved.";

  const whisperMock = await startMockHttpServer((req, res) => {
    if (req.method === "GET" && req.url === "/health") {
      res.writeHead(200, { "Content-Type": "application/json" });
      res.end(JSON.stringify({ status: "ok" }));
      return;
    }
    if (req.method === "POST" && req.url === "/inference") {
      const chunks = [];
      req.on("data", (chunk) => chunks.push(chunk));
      req.on("end", () => {
        const body = Buffer.concat(chunks);
        assert.ok(body.length > 0, "Expected non-empty uploaded recording");
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(
          JSON.stringify({
            text: mockTranscript,
            duration: 14.5,
          })
        );
      });
      return;
    }
    res.writeHead(404);
    res.end();
  });

  const llamaMock = await startMockHttpServer((req, res) => {
    if (req.method === "GET" && req.url === "/health") {
      res.writeHead(llamaAvailable ? 200 : 503, { "Content-Type": "application/json" });
      res.end(JSON.stringify({ status: llamaAvailable ? "ok" : "loading" }));
      return;
    }
    if (req.method === "POST" && req.url === "/v1/chat/completions") {
      const chunks = [];
      req.on("data", (chunk) => chunks.push(chunk));
      req.on("end", () => {
        lastLlamaRequest = Buffer.concat(chunks).toString();
        if (!llamaAvailable) {
          res.writeHead(503, { "Content-Type": "application/json" });
          res.end(JSON.stringify({ error: "loading" }));
          return;
        }
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(
          JSON.stringify({
            choices: [
              {
                message: {
                  content: JSON.stringify({
                    title: "Sidecar Milestone Wrapped",
                    summary: "I finished the sidecar supervision work tonight and felt relieved.",
                    mood: "grateful",
                    tags: ["work", "rust", "relief"],
                    action_items: ["Push the branch tomorrow"],
                  }),
                },
              },
            ],
          })
        );
      });
      return;
    }
    res.writeHead(404);
    res.end();
  });

  const serverPort = await getFreePort();
  const cdpPort = await getFreePort();
  const baseUrl = `http://127.0.0.1:${serverPort}`;

  let serverProc = spawn(serverBin, [], {
    env: {
      ...process.env,
      JOURNALS_DIR: journalsDir,
      BACKEND_HOST: "127.0.0.1",
      BACKEND_PORT: String(serverPort),
      DAY_BOUNDARY_HOUR: "4",
      TLS_ENABLED: "false",
      MDNS_ENABLED: "false",
      TRAY_ENABLED: "false",
      WHISPER_SERVER_URL: whisperMock.url,
      LLAMA_SERVER_URL: llamaMock.url,
    },
    stdio: "ignore",
  });

  let chromeProc = null;
  let cdp = null;

  try {
    await waitForHttp(`${baseUrl}/health`);

    chromeProc = spawn(
      browserPath,
      [
        "--headless=new",
        `--remote-debugging-port=${cdpPort}`,
        `--user-data-dir=${chromeProfileDir}`,
        "--use-fake-ui-for-media-stream",
        "--use-fake-device-for-media-stream",
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-gpu",
        "about:blank",
      ],
      { stdio: "ignore" }
    );

    const targetsRes = await waitForHttp(`http://127.0.0.1:${cdpPort}/json/list`);
    const targets = await targetsRes.json();
    const pageTarget = targets.find((item) => item.type === "page");
    assert.ok(pageTarget?.webSocketDebuggerUrl, "Expected a CDP page target");

    cdp = new CDPClient(pageTarget.webSocketDebuggerUrl);
    await cdp.connect();

    await cdp.send("Emulation.setDeviceMetricsOverride", {
      width: 390,
      height: 844,
      deviceScaleFactor: 3,
      mobile: true,
    });

    // Intercept the Prompts request so the Record tab is deterministically observed
    // while Prompts are unavailable and while they are still loading.
    const promptUiExpr = `(() => ({
      nextDisabled: document.getElementById('next-prompt-btn').disabled,
      preview: document.getElementById('prompt-preview').textContent,
    }))()`;
    const tapPromptControlsExpr = `(() => {
      document.getElementById('next-prompt-btn').click();
      document.getElementById('toggle-prompt-btn').click();
      document.getElementById('toggle-prompt-btn').click();
    })()`;
    await cdp.send("Fetch.enable", { patterns: [{ urlPattern: "*/prompts", requestStage: "Request" }] });

    // 0a. When the Prompts request fails, "Another prompt" stays disabled, even after toggling freeform
    let promptsPaused = cdp.waitForEvent("Fetch.requestPaused");
    await cdp.send("Page.navigate", { url: `${baseUrl}/` });
    await cdp.send("Fetch.failRequest", {
      requestId: (await promptsPaused).requestId,
      errorReason: "ConnectionRefused",
    });
    await cdp.waitFor("document.getElementById('prompt-preview').textContent.includes('unavailable')");
    await cdp.eval(tapPromptControlsExpr);
    assert.deepEqual(await cdp.eval(promptUiExpr), {
      nextDisabled: true,
      preview: "Prompts unavailable while laptop is offline.",
    });

    // 0b. While Prompts are still loading, tapping the Prompt controls changes nothing.
    // Park on a blank page first so a /prompts retry from the previous page can't be
    // mistaken for the fresh page's request.
    await cdp.send("Fetch.disable");
    await cdp.send("Page.navigate", { url: "about:blank" });
    await cdp.waitFor("location.href === 'about:blank'");
    await cdp.send("Fetch.enable", { patterns: [{ urlPattern: "*/prompts", requestStage: "Request" }] });
    promptsPaused = cdp.waitForEvent("Fetch.requestPaused");
    await cdp.send("Page.navigate", { url: `${baseUrl}/` });
    const { requestId: promptsRequestId } = await promptsPaused;
    await cdp.eval(tapPromptControlsExpr);
    assert.deepEqual(await cdp.eval(promptUiExpr), {
      nextDisabled: true,
      preview: "Loading prompts…",
    });
    await cdp.send("Fetch.continueRequest", { requestId: promptsRequestId });
    await cdp.send("Fetch.disable");

    await cdp.waitFor(
      "document.getElementById('offline-banner').hidden === true && document.getElementById('mood-filter-bar')?.children.length > 0"
    );

    // 1. Switch to Record tab and verify recording is enabled even while LLM is unavailable (ADR-0003)
    await cdp.eval("document.querySelector('[data-tab=\"record\"]').click()");
    await cdp.waitFor("!document.getElementById('panel-record').hidden");
    await cdp.waitFor("document.getElementById('record-toggle-btn').disabled === false");

    const readinessText = await cdp.eval("document.getElementById('record-readiness-copy').textContent");
    assert.ok(readinessText.includes("Transcription is ready"));

    // 2. Once Prompts have loaded, choose the second optional Prompt
    await cdp.waitFor("document.getElementById('next-prompt-btn').disabled === false");

    const nextPromptStyleExpr = `(() => {
      const btn = document.getElementById('next-prompt-btn');
      const style = getComputedStyle(btn);
      return { disabled: btn.disabled, opacity: Number(style.opacity), cursor: style.cursor };
    })()`;
    const enabledStyle = await cdp.eval(nextPromptStyleExpr);
    assert.equal(enabledStyle.opacity, 1);
    assert.equal(enabledStyle.cursor, "pointer");

    // Freeform mode disables "Another prompt" with visibly disabled styling
    await cdp.eval("document.getElementById('toggle-prompt-btn').click()");
    const freeformStyle = await cdp.eval(nextPromptStyleExpr);
    assert.equal(freeformStyle.disabled, true);
    assert.ok(freeformStyle.opacity < 0.6, `Expected reduced opacity, got ${freeformStyle.opacity}`);
    assert.equal(freeformStyle.cursor, "not-allowed");

    await cdp.eval("document.getElementById('toggle-prompt-btn').click()");
    assert.equal(await cdp.eval("document.getElementById('next-prompt-btn').disabled"), false);

    const initialPrompt = await cdp.eval("document.getElementById('prompt-preview').textContent");
    await cdp.eval("document.getElementById('next-prompt-btn').click()");
    const selectedPrompt = await cdp.eval("document.getElementById('prompt-preview').textContent");
    assert.notEqual(selectedPrompt, initialPrompt);

    // 3. Record a real MediaRecorder clip (fake audio device) and stop
    await cdp.eval("document.getElementById('record-toggle-btn').click()");
    await cdp.waitFor("document.getElementById('record-toggle-btn').classList.contains('is-recording')");
    await new Promise((r) => setTimeout(r, 350));
    await cdp.eval("document.getElementById('record-toggle-btn').click()");

    // 4. Transcription succeeds, processing fails -> Transcript preserved with Retry button
    await cdp.waitFor("!document.getElementById('transcript-recovery-card').hidden");
    assert.equal(
      await cdp.eval("document.getElementById('recovery-transcript').textContent"),
      mockTranscript
    );

    // 5. Bring llama-server up and click Retry processing without re-recording
    llamaAvailable = true;
    await cdp.eval("document.getElementById('retry-process-btn').click()");
    await cdp.waitFor("!document.getElementById('draft-review-card').hidden");

    assert.equal(
      await cdp.eval("document.getElementById('draft-title').value"),
      "Sidecar Milestone Wrapped"
    );
    assert.equal(
      await cdp.eval("document.getElementById('draft-transcript').textContent"),
      mockTranscript
    );
    assert.ok(
      (await cdp.eval("document.getElementById('draft-prompt-badge').textContent")).includes(selectedPrompt)
    );

    // 6. Edit Draft fields and save Entry
    await cdp.eval(`(() => {
      document.getElementById('draft-title').value = 'Sidecar Pipeline Complete';
      document.getElementById('draft-mood').value = 'excited';
      document.getElementById('draft-tags').value = 'rust, sidecars, milestone';
      document.getElementById('draft-summary').value = 'Completed the managed AI sidecars and recording pipeline.';
      document.getElementById('draft-action-items').value = 'Close issue #27';
    })()`);
    const click = id => cdp.eval(`document.getElementById('${id}').click()`);
    const fields = () => cdp.eval("Array.from(new FormData(document.querySelector('#draft-review-form')))");
    const manual = await fields();
    await cdp.eval("window.confirm = () => { window.warned = true; return false; }");
    await click("reprocess-draft-btn");
    assert.equal(await cdp.eval("!!window.warned"), true);
    assert.deepEqual(await fields(), manual);
    await cdp.eval("window.confirm = () => true");
    llamaAvailable = false;
    await click("reprocess-draft-btn");
    await cdp.waitFor("!document.querySelector('#transcript-recovery-card').hidden");
    await click("return-draft-btn");
    assert.deepEqual(await fields(), manual);
    await click("reprocess-draft-btn");
    await cdp.waitFor("!document.querySelector('#transcript-recovery-card').hidden");
    llamaAvailable = true;
    await click("retry-process-btn");
    await cdp.waitFor("!document.querySelector('#draft-review-card').hidden");
    assert.equal(await cdp.eval("document.querySelector('#draft-title').value"), "Sidecar Milestone Wrapped");
    await click("restore-draft-btn");
    assert.deepEqual(await fields(), manual);
    await cdp.eval(`(() => {
      document.getElementById('save-draft-btn').click();
    })()`);

    // 7. Verify navigation to saved Entry detail view with edited fields & immutable Transcript
    await cdp.waitFor(
      "!document.getElementById('panel-entries').hidden && !document.getElementById('entry-detail-view').hidden && document.getElementById('detail-title').textContent === 'Sidecar Pipeline Complete'"
    );
    assert.equal(
      await cdp.eval("document.getElementById('detail-transcript').textContent"),
      mockTranscript
    );
    assert.equal(
      await cdp.eval("document.getElementById('detail-mood').textContent"),
      "excited"
    );

    // 8. Verify exactly 1 JSON Entry file on disk (zero audio files) and zero browser storage
    const savedFiles = fs.readdirSync(journalsDir).filter((name) => name !== ".trash");
    assert.equal(savedFiles.length, 1);
    assert.ok(savedFiles[0].endsWith(".json"), `Expected only JSON entry file, got ${savedFiles[0]}`);

    const [saved] = await (await fetch(baseUrl + "/entries")).json();
    const endpoint = baseUrl + "/entries/" + saved.id;
    const read = async () => (await fetch(endpoint)).json();
    const before = await read();
    assert.equal(before.prompt, selectedPrompt);
    assert.equal(before.title, "Sidecar Pipeline Complete");
    llamaAvailable = false;
    assert.equal((await fetch(endpoint + "/reprocess", {method:"POST"})).status, 503);
    await click("detail-reprocess-btn");
    await cdp.waitFor("!document.querySelector('#detail-error').hidden");
    assert.deepEqual(await read(), before);
    llamaAvailable = true;
    await cdp.send("Fetch.enable", {patterns: [{urlPattern: "*/entries/*/reprocess"}]});
    const pending = cdp.waitForEvent("Fetch.requestPaused");
    await click("detail-reprocess-btn");
    await pending;
    await click("cancel-processing-btn");
    await cdp.send("Fetch.disable");
    assert.equal(await cdp.eval(isRenderedExpr("detail-edit-form")), false);
    assert.deepEqual(await read(), before);
    const review = async () => {
      await click("detail-reprocess-btn");
      await cdp.waitFor("document.querySelector('#save-edit-btn').textContent === 'Apply Draft'");
      assert.equal(await cdp.eval(isRenderedExpr("detail-read-mode")), true);
      assert.equal(await cdp.eval("document.querySelector('#edit-title').value"), "Sidecar Milestone Wrapped");
      for (const context of [selectedPrompt, mockTranscript, "milestone"]) assert.ok(lastLlamaRequest.includes(context));
    };
    await review();
    await click("cancel-edit-btn");
    assert.deepEqual(await read(), before);
    await review();
    await cdp.eval("document.querySelector('#edit-title').value = 'My revised title'");
    await click("save-edit-btn");
    await cdp.waitFor("document.querySelector('#detail-title').textContent === 'My revised title'");
    const after = await read();
    assert.equal(after.title, "My revised title");
    assert.equal(after.mood, "grateful");
    for (const key of ["id","created_at","raw_transcript","prompt","audio_duration_seconds"]) {
      assert.equal(after[key], before[key]);
    }
    assert.ok(fs.existsSync(path.join(journalsDir, savedFiles[0])));
    await cdp.waitFor("document.querySelector('.entry-card-title').textContent === 'My revised title'");
    await cdp.waitFor("document.querySelector('.mood-chart-point').dataset.mood === 'grateful'");

    const storageState = await cdp.eval(`(async () => ({
      localStorageKeys: localStorage.length,
      sessionStorageKeys: sessionStorage.length,
      indexedDbCount: indexedDB.databases ? (await indexedDB.databases()).length : 0,
      cacheCount: 'caches' in window ? (await caches.keys()).length : 0,
    }))()`);
    assert.equal(storageState.localStorageKeys, 0);
    assert.equal(storageState.sessionStorageKeys, 0);
    assert.equal(storageState.indexedDbCount, 0);
    assert.equal(storageState.cacheCount, 0);
  } finally {
    if (cdp) cdp.close();
    if (chromeProc) chromeProc.kill();
    if (serverProc) serverProc.kill();
    whisperMock.server.close();
    llamaMock.server.close();
    await removeTestProfile(tempRoot);
  }
});

function formatLocalIsoDate(date) {
  const y = date.getFullYear();
  const m = String(date.getMonth() + 1).padStart(2, "0");
  const d = String(date.getDate()).padStart(2, "0");
  return `${y}-${m}-${d}`;
}

test("iOS PWA mobile acceptance: Insights tab Streak edge cases, Mood/Valence trend, and Tag counts", async (t) => {
  const browserPath = findBrowser();
  if (!browserPath) {
    t.skip("No Chrome/Edge browser found on this machine.");
    return;
  }

  const serverBin = findServerBinary();
  const tempRoot = fs.mkdtempSync(path.join(os.tmpdir(), "nightly-pwa-insights-test-"));
  const journalsDir = path.join(tempRoot, "journals");
  const chromeProfileDir = path.join(tempRoot, "chrome-profile");
  fs.mkdirSync(journalsDir, { recursive: true });
  fs.mkdirSync(chromeProfileDir, { recursive: true });

  // Derive current Journal Day under DAY_BOUNDARY_HOUR=4 so the test is deterministic at any hour.
  const now = new Date();
  const currentJournalDate = new Date(
    now.getFullYear(),
    now.getMonth(),
    now.getDate() - (now.getHours() < 4 ? 1 : 0),
    12,
    0,
    0
  );
  const currentJournalDayStr = formatLocalIsoDate(currentJournalDate);

  // Post-midnight Entry at 01:30 local on currentJournalDate -> belongs to yesterday's Journal Day (currentJournalDate - 1)
  const postMidnightYesterday = new Date(
    currentJournalDate.getFullYear(),
    currentJournalDate.getMonth(),
    currentJournalDate.getDate(),
    1,
    30,
    0
  );
  const twoDaysAgoEvening = new Date(
    currentJournalDate.getFullYear(),
    currentJournalDate.getMonth(),
    currentJournalDate.getDate() - 2,
    21,
    0,
    0
  );
  // Gap at currentJournalDate - 3 so streak stays 2 (yesterday + 2 days ago), with current Journal Day unwritten
  const fourDaysAgoEvening = new Date(
    currentJournalDate.getFullYear(),
    currentJournalDate.getMonth(),
    currentJournalDate.getDate() - 4,
    20,
    0,
    0
  );

  const entryOldest = writeEntryFixture(journalsDir, {
    createdAt: fourDaysAgoEvening,
    title: "Tense Sprint",
    summary: "Felt stretched thin before the weekend.",
    mood: "anxious",
    tags: ["walk", "work", "focus", "deadline", "coffee"],
    actionItems: [],
    transcript: "One two three.",
  });

  writeEntryFixture(journalsDir, {
    createdAt: twoDaysAgoEvening,
    title: "Quiet Evening Walk",
    summary: "Slow walk around the neighborhood.",
    mood: "reflective",
    tags: ["walk", "night", "calm", "errands", "inbox"],
    actionItems: [],
    transcript: "Four five six seven.",
  });

  const entryPostMidnight = writeEntryFixture(journalsDir, {
    createdAt: postMidnightYesterday,
    title: "Post Midnight Gratitude",
    summary: "Wrote at 1:30am about yesterday's progress.",
    mood: "grateful",
    tags: ["walk", "night", "rest"],
    actionItems: [],
    transcript: "Eight nine ten eleven twelve.",
  });

  const serverPort = await getFreePort();
  const cdpPort = await getFreePort();
  const baseUrl = `http://127.0.0.1:${serverPort}`;

  let serverProc = spawn(serverBin, [], {
    env: {
      ...process.env,
      JOURNALS_DIR: journalsDir,
      BACKEND_HOST: "127.0.0.1",
      BACKEND_PORT: String(serverPort),
      DAY_BOUNDARY_HOUR: "4",
      TLS_ENABLED: "false",
      MDNS_ENABLED: "false",
      TRAY_ENABLED: "false",
    },
    stdio: "ignore",
  });

  let chromeProc = null;
  let cdp = null;

  try {
    await waitForHttp(`${baseUrl}/health`);

    chromeProc = spawn(
      browserPath,
      [
        "--headless=new",
        `--remote-debugging-port=${cdpPort}`,
        `--user-data-dir=${chromeProfileDir}`,
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-gpu",
        "about:blank",
      ],
      { stdio: "ignore" }
    );

    const targetsRes = await waitForHttp(`http://127.0.0.1:${cdpPort}/json/list`);
    const targets = await targetsRes.json();
    const pageTarget = targets.find((item) => item.type === "page");
    assert.ok(pageTarget?.webSocketDebuggerUrl, "Expected a CDP page target");

    cdp = new CDPClient(pageTarget.webSocketDebuggerUrl);
    await cdp.connect();

    // Emulate iPhone 14 mobile viewport (390x844)
    await cdp.send("Emulation.setDeviceMetricsOverride", {
      width: 390,
      height: 844,
      deviceScaleFactor: 3,
      mobile: true,
    });

    await cdp.send("Page.navigate", { url: `${baseUrl}/` });
    await cdp.waitFor("document.querySelectorAll('.entry-card').length === 3");

    // 0. Entry card Mood pills align with the first line of a multi-line Title, not its middle
    const pillAlignment = await cdp.eval(`(() => {
      const card = document.querySelector('.entry-card');
      const title = card.querySelector('.entry-card-title');
      const originalTitle = title.textContent;
      title.textContent = 'A much longer evening Title that has to wrap across several lines on a phone';
      const titleRect = title.getBoundingClientRect();
      const pillRect = card.querySelector('.mood-pill').getBoundingClientRect();
      const lineHeight = parseFloat(getComputedStyle(title).lineHeight) || 20;
      title.textContent = originalTitle;
      return { titleLines: Math.round(titleRect.height / lineHeight), topGap: pillRect.top - titleRect.top, pillHeight: pillRect.height };
    })()`);
    assert.ok(pillAlignment.titleLines >= 2, `Expected a wrapped Title, got ${pillAlignment.titleLines} line(s)`);
    assert.ok(
      pillAlignment.topGap >= -2 && pillAlignment.topGap <= 4,
      `Mood pill should align with the Title's first line (offset ${pillAlignment.topGap}px)`
    );

    // 1. Switch to Insights tab
    await cdp.eval("document.querySelector('[data-tab=\"insights\"]').click()");
    await cdp.waitFor("!document.getElementById('panel-insights').hidden");
    await cdp.waitFor("document.querySelectorAll('.mood-chart-point').length === 3");

    // 2. Verify Streak (2 days: unwritten current Journal Day preserves yesterday's post-midnight Entry + 2 days ago)
    const summary = await cdp.eval(`(() => ({
      streakValue: document.getElementById('insights-streak-value').textContent,
      streakNote: document.getElementById('insights-streak-note').textContent,
      totalEntries: document.getElementById('insights-total-entries').textContent,
      totalWords: document.getElementById('insights-total-words').textContent,
      emptyHidden: document.getElementById('insights-empty').hidden,
      overflowX: document.documentElement.scrollWidth > window.innerWidth,
    }))()`);

    assert.equal(summary.streakValue, "2 days");
    assert.ok(
      summary.streakNote.includes(currentJournalDayStr),
      `Expected streak note to include ${currentJournalDayStr}, got ${summary.streakNote}`
    );
    assert.equal(summary.totalEntries, "3");
    assert.equal(summary.totalWords, "12");
    assert.equal(summary.emptyHidden, true);
    assert.equal(summary.overflowX, false, "Insights mobile layout should not overflow horizontally");

    // 3. Verify Mood/Valence trend points in chronological order with expected Valences
    const moodPoints = await cdp.eval(`
      Array.from(document.querySelectorAll('.mood-chart-point')).map(el => ({
        entryId: el.dataset.entryId,
        mood: el.dataset.mood,
        valence: Number(el.dataset.valence),
        journalDay: el.dataset.journalDay,
      }))
    `);
    const yesterdayJournalDayStr = formatLocalIsoDate(
      new Date(
        currentJournalDate.getFullYear(),
        currentJournalDate.getMonth(),
        currentJournalDate.getDate() - 1,
        12,
        0,
        0
      )
    );
    assert.equal(moodPoints.length, 3);
    assert.equal(moodPoints[0].entryId, entryOldest.id);
    assert.equal(moodPoints[0].mood, "anxious");
    assert.equal(moodPoints[0].valence, -1);
    assert.equal(moodPoints[1].mood, "reflective");
    assert.equal(moodPoints[1].valence, 0);
    assert.equal(moodPoints[2].entryId, entryPostMidnight.id);
    assert.equal(moodPoints[2].mood, "grateful");
    assert.equal(moodPoints[2].valence, 1);
    assert.equal(moodPoints[2].journalDay, yesterdayJournalDayStr);

    // 3b. Chart points are exposed to assistive technology as buttons. The chart SVG must be a
    // labelled group: an "image" role makes its children presentational, hiding the points.
    const { root: domRoot } = await cdp.send("DOM.getDocument", { depth: 0 });
    const { nodeId: chartSvgNodeId } = await cdp.send("DOM.querySelector", {
      nodeId: domRoot.nodeId,
      selector: ".mood-chart-svg",
    });
    const { nodes: [chartSvgAx] } = await cdp.send("Accessibility.getPartialAXTree", {
      nodeId: chartSvgNodeId,
      fetchRelatives: false,
    });
    assert.equal(chartSvgAx.role?.value, "group", `Chart SVG role is ${chartSvgAx.role?.value}`);
    assert.match(chartSvgAx.name?.value || "", /Mood over time across 3 Entries/);

    // 3c. Mobile: comfortable touch targets, crisp small dots, and clear space from the −1 label
    const mobileChart = await cdp.eval(MOOD_CHART_GEOMETRY_EXPR);
    assert.ok(mobileChart.minHitPx >= 32, `Chart point hit area is only ${mobileChart.minHitPx}px`);
    assert.ok(mobileChart.maxDotPx <= 16, `Visible chart dots should stay small, got ${mobileChart.maxDotPx}px`);
    assert.ok(mobileChart.labelGapPx >= 12, `Leftmost point crowds the −1 label (gap ${mobileChart.labelGapPx}px)`);
    const { nodes: axNodes } = await cdp.send("Accessibility.getFullAXTree");
    const chartButtonNames = axNodes
      .filter((node) => !node.ignored && node.role?.value === "button")
      .map((node) => node.name?.value || "")
      .filter((name) => / · (anxious|reflective|grateful) /.test(name));
    assert.deepEqual(
      chartButtonNames.map((name) => name.split(" · ")[0]),
      ["Tense Sprint", "Quiet Evening Walk", "Post Midnight Gratitude"]
    );

    // 4. Verify Tag counts ordered by frequency desc, then alphabetically. A large Tag
    // vocabulary is capped to the top 8 so Weekly Reviews stay reachable, with a toggle.
    const VISIBLE_TAG_COUNTS_EXPR = `
      Array.from(document.querySelectorAll('.frequent-tag-button'))
        .filter(btn => btn.getClientRects().length > 0)
        .map(btn => ({
          tag: btn.dataset.tag,
          count: Number(btn.dataset.count),
          label: btn.querySelector('.frequent-tag-count').textContent,
        }))
    `;
    const allTagCounts = [
      { tag: "walk", count: 3, label: "3 entries" },
      { tag: "night", count: 2, label: "2 entries" },
      { tag: "calm", count: 1, label: "1 entry" },
      { tag: "coffee", count: 1, label: "1 entry" },
      { tag: "deadline", count: 1, label: "1 entry" },
      { tag: "errands", count: 1, label: "1 entry" },
      { tag: "focus", count: 1, label: "1 entry" },
      { tag: "inbox", count: 1, label: "1 entry" },
      { tag: "rest", count: 1, label: "1 entry" },
      { tag: "work", count: 1, label: "1 entry" },
    ];
    assert.deepEqual(await cdp.eval(VISIBLE_TAG_COUNTS_EXPR), allTagCounts.slice(0, 8));
    const tagToggle = () => cdp.eval(`(() => {
      const btn = document.getElementById('insights-tags-toggle');
      return btn && btn.getClientRects().length > 0
        ? { text: btn.textContent.trim(), expanded: btn.getAttribute('aria-expanded') }
        : null;
    })()`);
    assert.deepEqual(await tagToggle(), { text: "Show all 10 Tags", expanded: "false" });
    await cdp.eval("document.getElementById('insights-tags-toggle').click()");
    assert.deepEqual(await cdp.eval(VISIBLE_TAG_COUNTS_EXPR), allTagCounts);
    assert.deepEqual(await tagToggle(), { text: "Show fewer", expanded: "true" });
    await cdp.eval("document.getElementById('insights-tags-toggle').click()");
    assert.deepEqual(await cdp.eval(VISIBLE_TAG_COUNTS_EXPR), allTagCounts.slice(0, 8));

    // 5. Tapping a Tag count filters the Entries tab by that tag
    await cdp.eval("document.querySelector('.frequent-tag-button[data-tag=\"night\"]').click()");
    await cdp.waitFor("!document.getElementById('panel-entries').hidden && document.querySelectorAll('.entry-card').length === 2");

    // 6. Returning to Insights, keyboard activation of a Mood chart point opens that Entry detail
    await cdp.eval("document.querySelector('[data-tab=\"insights\"]').click()");
    await cdp.waitFor("!document.getElementById('panel-insights').hidden");
    await cdp.eval(`document.querySelector('.mood-chart-point[data-entry-id="${entryOldest.id}"]').focus()`);
    assert.equal(
      await cdp.eval(`document.activeElement?.dataset.entryId`),
      entryOldest.id,
      "Mood chart points must be keyboard-focusable"
    );
    await cdp.send("Input.dispatchKeyEvent", { type: "keyDown", key: "Enter", code: "Enter", windowsVirtualKeyCode: 13 });
    await cdp.send("Input.dispatchKeyEvent", { type: "keyUp", key: "Enter", code: "Enter", windowsVirtualKeyCode: 13 });
    await cdp.waitFor(
      "!document.getElementById('entry-detail-view').hidden && document.getElementById('detail-title').textContent === 'Tense Sprint'"
    );

    // ...and tapping a point does the same
    await cdp.eval("document.querySelector('[data-tab=\"insights\"]').click()");
    await cdp.waitFor("!document.getElementById('panel-insights').hidden");
    // A real pointer tap at the visible dot's centre (exercises the hit circle, not a synthetic event)
    const tapPoint = await cdp.eval(`(() => {
      const dot = document.querySelector('.mood-chart-point[data-entry-id="${entryPostMidnight.id}"] .mood-chart-dot');
      dot.scrollIntoView({ block: 'center' });
      const r = dot.getBoundingClientRect();
      return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
    })()`);
    for (const type of ["mousePressed", "mouseReleased"]) {
      await cdp.send("Input.dispatchMouseEvent", { type, x: tapPoint.x, y: tapPoint.y, button: "left", clickCount: 1 });
    }
    await cdp.waitFor(
      "!document.getElementById('panel-entries').hidden && !document.getElementById('entry-detail-view').hidden && document.getElementById('detail-title').textContent === 'Post Midnight Gratitude'"
    );

    // 7. Desktop (1280x800): the chart keeps proportional height, dot size and label size
    await cdp.send("Emulation.setDeviceMetricsOverride", {
      width: 1280,
      height: 800,
      deviceScaleFactor: 1,
      mobile: false,
    });
    await cdp.eval("document.querySelector('[data-tab=\"insights\"]').click()");
    // Wait for the resize redraw: the chart's coordinate width matches its rendered width
    await cdp.waitFor(`(() => {
      const svg = document.querySelector('.mood-chart-svg');
      return svg && svg.getBoundingClientRect().width > 500 &&
        Math.abs(svg.viewBox.baseVal.width - svg.getBoundingClientRect().width) < 2;
    })()`);
    const desktopChart = await cdp.eval(MOOD_CHART_GEOMETRY_EXPR);
    assert.ok(desktopChart.svgWidth > mobileChart.svgWidth, "Chart should use the wider desktop column");
    assert.ok(desktopChart.svgHeight <= 240, `Desktop chart is too tall: ${desktopChart.svgHeight}px`);
    assert.ok(desktopChart.maxDotPx <= 16, `Desktop chart dots are oversized: ${desktopChart.maxDotPx}px`);
    assert.ok(desktopChart.dotStrokePx <= 3, `Desktop chart strokes are oversized: ${desktopChart.dotStrokePx}px`);
    assert.ok(
      desktopChart.axisFontPx <= desktopChart.headingFontPx + 1,
      `Axis labels (${desktopChart.axisFontPx}px) must not outgrow card headings (${desktopChart.headingFontPx}px)`
    );
    assert.ok(desktopChart.minHitPx >= 32);

    await cdp.eval(`(() => {
      const range = document.querySelector('#insights-range');
      window.changeRange = value => { range.value = value; range.dispatchEvent(new Event('change')); };
      const original = window.fetch;
      window.fetch = (url, opts) => String(url).includes('days=7')
        ? new Promise(resolve => { window.releaseRange = () => resolve(Response.json({total_entries: 999})); })
        : original(url, opts);
      changeRange('7');
      changeRange('custom');
      for (const input of document.querySelectorAll('#custom-range input')) input.value = '${currentJournalDayStr}';
      document.querySelector('#custom-range input').dispatchEvent(new Event('change', {bubbles:true}));
    })()`);
    await cdp.waitFor("!document.querySelector('#insights-empty').hidden");
    await cdp.eval("releaseRange()");
    await new Promise(resolve => setTimeout(resolve, 100));
    assert.equal(await cdp.eval("document.querySelector('#insights-total-entries').textContent"), "0");
    const previous = new Date(currentJournalDate);
    previous.setDate(previous.getDate() - 1);
    await cdp.eval(`(() => {
      for (const input of document.querySelectorAll('#custom-range input')) input.value = '${formatLocalIsoDate(previous)}';
      document.querySelector('#range-start').dispatchEvent(new Event('change', {bubbles:true}));
    })()`);
    await cdp.waitFor("document.querySelectorAll('.mood-chart-point').length === 1");
    await cdp.eval(`document.querySelector('.frequent-tag-button[data-tag="walk"]').click()`);
    await cdp.waitFor(`document.querySelectorAll('.entry-card').length === 1 && document.querySelector('.entry-card').dataset.entryId === '${entryPostMidnight.id}'`);
    await cdp.eval("document.querySelector('#clear-date').click()");
    await cdp.waitFor("document.querySelectorAll('.entry-card').length === 3");
    await cdp.eval("document.querySelector('[data-tab=insights]').click()");
    await cdp.eval("changeRange('all')");
    await cdp.waitFor("document.querySelector('#insights-total-entries').textContent === '3'");

    // Same instant and ten seconds apart on the same row, with a later outlier.
    await cdp.eval(`(async () => {
      const original = window.fetch;
      const data = await (await original('/insights')).json();
      const [first, second, last] = data.mood_over_time;
      second.created_at = first.created_at;
      second.valence = first.valence;
      const near = {...first, title: 'Near', entry_id: 'near',
        created_at: new Date(Date.parse(first.created_at) + 10000).toISOString()};
      data.mood_over_time = [first, second, near, last];
      window.fetch = (url, opts) => String(url).endsWith('/insights')
        ? Promise.resolve(Response.json(data)) : original(url, opts);
    })()`);
    for (const width of [1280, 390]) {
      await cdp.send("Emulation.setDeviceMetricsOverride", {width, height: 844, deviceScaleFactor: 1, mobile: width === 390});
      await cdp.eval("document.querySelector('[data-tab=insights]').click()");
      await cdp.waitFor("document.querySelectorAll('.mood-chart-point').length === 4");
      assert.ok((await cdp.eval(MOOD_CHART_GEOMETRY_EXPR)).minHitPx >= 32);
      const tap = async selector => {
        const pos = await cdp.eval(`(() => {
          const el = document.querySelector('${selector}');
          el.scrollIntoView({block:'center'});
          const r = el.getBoundingClientRect();
          return {x:r.x+r.width/2, y:r.y+r.height/2};
        })()`);
        for (const type of ['mousePressed','mouseReleased']) {
          await cdp.send('Input.dispatchMouseEvent', {type, ...pos, button:'left', clickCount:1});
        }
      };
      await tap('.mood-chart-dot');
      await cdp.waitFor("document.querySelectorAll('dialog[open] button[data-entry-id]').length === 3");
      await tap(`dialog button[data-entry-id="${entryOldest.id}"]`);
      await cdp.waitFor("!document.querySelector('#entry-detail-view').hidden && document.querySelector('#detail-title').textContent === 'Tense Sprint'");
      await cdp.eval("document.querySelector('#detail-back-btn').click()");
      await cdp.waitFor("!document.querySelector('#panel-insights').hidden");
      const enter = async () => {
        for (const type of ['keyDown','keyUp']) await cdp.send("Input.dispatchKeyEvent", {type, key:'Enter', code:'Enter', text: type === 'keyDown' ? '\r' : '', windowsVirtualKeyCode:13});
      };
      await cdp.eval("document.querySelector('.mood-chart-point').focus()");
      await enter();
      await cdp.eval("document.querySelectorAll('dialog[open] button[data-entry-id]')[1].focus()");
      await enter();
      await cdp.waitFor("!document.querySelector('#entry-detail-view').hidden && document.querySelector('#detail-title').textContent === 'Quiet Evening Walk'");
      await cdp.eval("document.querySelector('#detail-back-btn').click()");
    }

    // 8. Desktop: the fixed bottom tab bar's tabs sit inside the 720px content column
    // (its background may span the viewport, but the tabs must not spread past the header).
    const tabBarGeometry = await cdp.eval(`(() => {
      const header = document.querySelector('.app-header').getBoundingClientRect();
      const tabs = Array.from(document.querySelectorAll('.bottom-tab-bar .tab-btn')).map(b => b.getBoundingClientRect());
      return {
        headerLeft: header.left,
        headerRight: header.right,
        tabsLeft: Math.min(...tabs.map(r => r.left)),
        tabsRight: Math.max(...tabs.map(r => r.right)),
      };
    })()`);
    assert.ok(
      Math.abs(tabBarGeometry.tabsLeft - tabBarGeometry.headerLeft) <= 1 &&
        Math.abs(tabBarGeometry.tabsRight - tabBarGeometry.headerRight) <= 1,
      `Desktop tabs span ${tabBarGeometry.tabsLeft}–${tabBarGeometry.tabsRight}px but the content column is ${tabBarGeometry.headerLeft}–${tabBarGeometry.headerRight}px`
    );
  } finally {
    if (cdp) cdp.close();
    if (chromeProc) chromeProc.kill();
    if (serverProc) serverProc.kill();
    await removeTestProfile(tempRoot);
  }
});

test("iOS PWA mobile acceptance: Settings manual server URL override persists without storing Entries or Recordings", async (t) => {
  const browserPath = findBrowser();
  if (!browserPath) {
    t.skip("No Chrome/Edge browser found on this machine.");
    return;
  }

  const serverBin = findServerBinary();
  const tempRoot = fs.mkdtempSync(path.join(os.tmpdir(), "nightly-pwa-url-override-"));
  const journalsDirA = path.join(tempRoot, "journals-a");
  const journalsDirB = path.join(tempRoot, "journals-b");
  const certsDirA = path.join(tempRoot, "certs-a");
  const certsDirB = path.join(tempRoot, "certs-b");
  const chromeProfileDir = path.join(tempRoot, "chrome-profile");
  fs.mkdirSync(journalsDirA, { recursive: true });
  fs.mkdirSync(journalsDirB, { recursive: true });
  fs.mkdirSync(chromeProfileDir, { recursive: true });

  writeEntryFixture(journalsDirA, {
    createdAt: new Date(2026, 4, 10, 21, 0, 0),
    title: "Primary Laptop Entry",
    summary: "Served from the default origin.",
    mood: "reflective",
    tags: ["home", "lan", "local"],
    actionItems: [],
    transcript: "Transcript on primary server.",
  });

  writeEntryFixture(journalsDirB, {
    createdAt: new Date(2026, 4, 10, 22, 0, 0),
    title: "Tailscale Override Entry",
    summary: "Served from the manually configured server URL override.",
    mood: "hopeful",
    tags: ["tailscale", "remote", "override"],
    actionItems: [],
    transcript: "Transcript on override server.",
  });

  const portA = await getFreePort();
  const portB = await getFreePort();
  const cdpPort = await getFreePort();
  const baseUrlA = `http://127.0.0.1:${portA}`;
  const baseUrlB = `http://127.0.0.1:${portB}`;

  let serverA = spawn(serverBin, [], {
    env: {
      ...process.env,
      JOURNALS_DIR: journalsDirA,
      TLS_CERT_DIR: certsDirA,
      BACKEND_HOST: "127.0.0.1",
      BACKEND_PORT: String(portA),
      TLS_ENABLED: "false",
      MDNS_ENABLED: "false",
      TRAY_ENABLED: "false",
    },
    stdio: "ignore",
  });

  let serverB = spawn(serverBin, [], {
    env: {
      ...process.env,
      JOURNALS_DIR: journalsDirB,
      TLS_CERT_DIR: certsDirB,
      BACKEND_HOST: "127.0.0.1",
      BACKEND_PORT: String(portB),
      TLS_ENABLED: "false",
      MDNS_ENABLED: "false",
      TRAY_ENABLED: "false",
    },
    stdio: "ignore",
  });

  let chromeProc = null;
  let cdp = null;

  try {
    await waitForHttp(`${baseUrlA}/health`);
    await waitForHttp(`${baseUrlB}/health`);

    chromeProc = spawn(
      browserPath,
      [
        "--headless=new",
        `--remote-debugging-port=${cdpPort}`,
        `--user-data-dir=${chromeProfileDir}`,
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-gpu",
        "about:blank",
      ],
      { stdio: "ignore" }
    );

    const targetsRes = await waitForHttp(`http://127.0.0.1:${cdpPort}/json/list`);
    const targets = await targetsRes.json();
    const pageTarget = targets.find((item) => item.type === "page");
    assert.ok(pageTarget?.webSocketDebuggerUrl, "Expected a CDP page target");

    cdp = new CDPClient(pageTarget.webSocketDebuggerUrl);
    await cdp.connect();

    await cdp.send("Emulation.setDeviceMetricsOverride", {
      width: 390,
      height: 844,
      deviceScaleFactor: 3,
      mobile: true,
    });

    await cdp.send("Page.navigate", { url: `${baseUrlA}/` });
    await cdp.waitFor("document.querySelector('.entry-card-title')?.textContent === 'Primary Laptop Entry'");

    // Open Settings tab and verify CA profile link & default empty localStorage
    await cdp.eval("document.querySelector('[data-tab=\"settings\"]').click()");
    await cdp.waitFor("!document.getElementById('panel-settings').hidden");

    const initialSettings = await cdp.eval(`(() => ({
      activeUrl: document.getElementById('active-server-url')?.textContent,
      caHref: document.getElementById('ca-profile-download-link')?.getAttribute('href'),
      localStorageKeys: Object.keys(localStorage),
    }))()`);
    assert.equal(initialSettings.activeUrl, baseUrlA);
    assert.equal(initialSettings.caHref, "/setup/ca.mobileconfig");
    assert.deepEqual(initialSettings.localStorageKeys, []);

    // Sidecar status uses the shared Title Case vocabulary and semantic status styling
    // (no sidecars run in this test, so the laptop server reports itself degraded).
    await cdp.waitFor("document.getElementById('health-overall').textContent !== '—'");
    const healthStatus = await cdp.eval(`(() => {
      const ink = getComputedStyle(document.body).color;
      return ['health-overall', 'health-transcription', 'health-processing'].map((id) => {
        const el = document.getElementById(id);
        return { text: el.textContent, status: el.dataset.status, styled: getComputedStyle(el).color !== ink };
      });
    })()`);
    assert.deepEqual(healthStatus, [
      { text: "Degraded", status: "degraded", styled: true },
      { text: "Unavailable", status: "unavailable", styled: true },
      { text: "Unavailable", status: "unavailable", styled: true },
    ]);

    // Reject invalid URL scheme
    await cdp.eval(`(() => {
      document.getElementById('server-url-input').value = 'ftp://invalid.local';
      document.getElementById('server-url-form').requestSubmit();
    })()`);
    await cdp.waitFor("!document.getElementById('server-url-error').hidden");
    assert.equal(await cdp.eval("localStorage.length"), 0);

    // Save valid manual server URL override (with trailing slash to verify normalization)
    await cdp.eval(`(() => {
      document.getElementById('server-url-input').value = '${baseUrlB}/';
      document.getElementById('server-url-form').requestSubmit();
    })()`);
    await cdp.waitFor(`document.getElementById('active-server-url').textContent === '${baseUrlB}'`);

    // Switch to Entries tab -> should now show Entry from Server B
    await cdp.eval("document.querySelector('[data-tab=\"entries\"]').click()");
    await cdp.waitFor("document.querySelector('.entry-card-title')?.textContent === 'Tailscale Override Entry'");

    // Verify localStorage contains ONLY the server URL override key and zero Entry/Recording data
    const storageAfterSave = await cdp.eval(`(async () => ({
      keys: Object.keys(localStorage),
      storedUrl: localStorage.getItem('nightly_journal_server_url'),
      sessionStorageKeys: sessionStorage.length,
      indexedDbCount: indexedDB.databases ? (await indexedDB.databases()).length : 0,
      cacheCount: 'caches' in window ? (await caches.keys()).length : 0,
    }))()`);
    assert.deepEqual(storageAfterSave.keys, ["nightly_journal_server_url"]);
    assert.equal(storageAfterSave.storedUrl, baseUrlB);
    assert.equal(storageAfterSave.sessionStorageKeys, 0);
    assert.equal(storageAfterSave.indexedDbCount, 0);
    assert.equal(storageAfterSave.cacheCount, 0);

    // Reload page -> override persists and still loads from Server B
    await cdp.send("Page.reload", { ignoreCache: true });
    await cdp.waitFor("document.querySelector('.entry-card-title')?.textContent === 'Tailscale Override Entry'");

    // Reset override -> clears localStorage and restores Server A
    await cdp.eval("document.querySelector('[data-tab=\"settings\"]').click()");
    await cdp.waitFor("!document.getElementById('reset-server-url-btn').hidden");
    await cdp.eval("document.getElementById('reset-server-url-btn').click()");
    await cdp.waitFor(`document.getElementById('active-server-url').textContent === '${baseUrlA}'`);
    assert.equal(await cdp.eval("localStorage.length"), 0);

    await cdp.eval("document.querySelector('[data-tab=\"entries\"]').click()");
    await cdp.waitFor("document.querySelector('.entry-card-title')?.textContent === 'Primary Laptop Entry'");
  } finally {
    if (cdp) cdp.close();
    if (chromeProc) chromeProc.kill();
    if (serverA) serverA.kill();
    if (serverB) serverB.kill();
    await removeTestProfile(tempRoot);
  }
});

test("iOS PWA mobile acceptance: Weekly Reviews toggle, sync, outdated on Entry edit, regenerate, and delete", async (t) => {
  const browserPath = findBrowser();
  if (!browserPath) {
    t.skip("No Chrome/Edge browser found on this machine.");
    return;
  }

  const serverBin = findServerBinary();
  const tempRoot = fs.mkdtempSync(path.join(os.tmpdir(), "nightly-pwa-weekly-"));
  const journalsDir = path.join(tempRoot, "journals");
  const chromeProfileDir = path.join(tempRoot, "chrome-profile");
  fs.mkdirSync(journalsDir, { recursive: true });
  fs.mkdirSync(chromeProfileDir, { recursive: true });

  // Completed Monday–Sunday week: 2026-05-04 (Mon) .. 2026-05-10 (Sun)
  const completedWeekEntry = writeEntryFixture(journalsDir, {
    createdAt: new Date(2026, 4, 6, 21, 0, 0),
    title: "Midweek Breakthrough",
    summary: "Solved a tricky bug and took a long evening walk.",
    mood: "hopeful",
    tags: ["work", "walk", "clarity"],
    actionItems: ["Document the fix"],
    transcript: "Today I solved a tricky bug and took a long evening walk.",
  });

  let llamaCallCount = 0;
  const mockLlama = http.createServer((req, res) => {
    if (req.url === "/health") {
      res.writeHead(200, { "Content-Type": "application/json" });
      res.end(JSON.stringify({ status: "ok" }));
      return;
    }
    if (req.url === "/v1/chat/completions" && req.method === "POST") {
      let body = "";
      req.on("data", (chunk) => {
        body += chunk;
      });
      req.on("end", () => {
        llamaCallCount += 1;
        const draft =
          llamaCallCount === 1
            ? {
                title: "Steady Progress Week",
                overview: "A focused week marked by problem solving and evening walks.",
                themes: ["problem solving", "evening walks"],
                highlights: ["Solved a tricky bug"],
                open_threads: ["Document the fix"],
              }
            : {
                title: "Refreshed Weekly Synthesis",
                overview: "Updated model interpretation reflecting the edited Entry.",
                themes: ["clarity", "follow-through"],
                highlights: ["Refined the reflection notes"],
                open_threads: [],
              };
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(
          JSON.stringify({
            id: `chatcmpl-weekly-${llamaCallCount}`,
            object: "chat.completion",
            choices: [
              {
                index: 0,
                message: { role: "assistant", content: JSON.stringify(draft) },
                finish_reason: "stop",
              },
            ],
          })
        );
      });
      return;
    }
    res.writeHead(404);
    res.end();
  });

  await new Promise((resolve) => mockLlama.listen(0, "127.0.0.1", resolve));
  const llamaPort = mockLlama.address().port;

  const serverPort = await getFreePort();
  const cdpPort = await getFreePort();
  const baseUrl = `http://127.0.0.1:${serverPort}`;

  const serverProc = spawn(serverBin, [], {
    env: {
      ...process.env,
      JOURNALS_DIR: journalsDir,
      BACKEND_HOST: "127.0.0.1",
      BACKEND_PORT: String(serverPort),
      DAY_BOUNDARY_HOUR: "4",
      LLAMA_SERVER_URL: `http://127.0.0.1:${llamaPort}`,
      TLS_ENABLED: "false",
      MDNS_ENABLED: "false",
      TRAY_ENABLED: "false",
    },
    stdio: "ignore",
  });

  let chromeProc = null;
  let cdp = null;

  try {
    await waitForHttp(`${baseUrl}/health`);

    chromeProc = spawn(
      browserPath,
      [
        "--headless=new",
        `--remote-debugging-port=${cdpPort}`,
        `--user-data-dir=${chromeProfileDir}`,
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-gpu",
        "about:blank",
      ],
      { stdio: "ignore" }
    );

    const targetsRes = await waitForHttp(`http://127.0.0.1:${cdpPort}/json/list`);
    const targets = await targetsRes.json();
    const pageTarget = targets.find((item) => item.type === "page");
    assert.ok(pageTarget?.webSocketDebuggerUrl, "Expected a CDP page target");

    cdp = new CDPClient(pageTarget.webSocketDebuggerUrl);
    await cdp.connect();

    await cdp.send("Emulation.setDeviceMetricsOverride", {
      width: 390,
      height: 844,
      deviceScaleFactor: 3,
      mobile: true,
    });

    await cdp.send("Page.navigate", { url: `${baseUrl}/` });
    await cdp.waitFor("document.querySelectorAll('.entry-card').length === 1");

    // 1. Open Insights tab and verify Weekly Reviews is Off by default
    await cdp.eval("document.querySelector('[data-tab=\"insights\"]').click()");
    await cdp.waitFor("!document.getElementById('panel-insights').hidden");
    assert.equal(
      await cdp.eval("document.getElementById('weekly-reviews-toggle').getAttribute('aria-checked')"),
      "false"
    );

    // 2. Toggle Weekly Reviews ON -> triggers sync and renders completed week review
    await cdp.eval("document.getElementById('weekly-reviews-toggle').click()");
    await cdp.waitFor("document.querySelectorAll('.weekly-review-card').length === 1");

    const generatedCard = await cdp.eval(`(() => {
      const card = document.querySelector('.weekly-review-card');
      return {
        weekStart: card.dataset.weekStart,
        outdated: card.dataset.outdated,
        range: card.querySelector('.weekly-review-range')?.textContent,
        badge: card.querySelector('.interpretation-badge')?.textContent,
        title: card.querySelector('.weekly-review-title')?.textContent,
        overview: card.querySelector('.weekly-review-overview')?.textContent,
        hasOutdatedBadge: Boolean(card.querySelector('.outdated-badge')),
      };
    })()`);
    assert.equal(generatedCard.weekStart, "2026-05-04");
    assert.equal(generatedCard.outdated, "false");
    assert.equal(generatedCard.range, "2026-05-04 – 2026-05-10");
    assert.equal(generatedCard.badge, "Model interpretation");
    assert.equal(generatedCard.title, "Steady Progress Week");
    assert.equal(generatedCard.hasOutdatedBadge, false);

    // Verify Weekly Review never appears as an Entry
    await cdp.eval("document.querySelector('[data-tab=\"entries\"]').click()");
    await cdp.waitFor("!document.getElementById('panel-entries').hidden");
    assert.equal(await cdp.eval("document.querySelectorAll('.entry-card').length"), 1);

    // 3. Edit the source Entry -> marks the Weekly Review outdated
    await cdp.eval(`document.querySelector('[data-entry-id="${completedWeekEntry.id}"]').click()`);
    await cdp.waitFor("!document.getElementById('entry-detail-view').hidden");
    await cdp.eval("document.getElementById('detail-edit-btn').click()");
    await cdp.waitFor("!document.getElementById('detail-edit-form').hidden");
    await cdp.eval(`(() => {
      document.getElementById('edit-summary').value = 'Updated summary with extra reflections.';
      document.getElementById('detail-edit-form').requestSubmit();
    })()`);
    await cdp.waitFor("document.getElementById('detail-summary').textContent === 'Updated summary with extra reflections.'");

    // Return to Insights tab -> verify Outdated badge is shown and sync has settled
    await cdp.eval("document.querySelector('[data-tab=\"insights\"]').click()");
    await cdp.waitFor(
      "document.querySelector('.weekly-review-card .outdated-badge') !== null && document.querySelector('.weekly-review-card [data-action=\"regenerate\"]')?.disabled === false"
    );

    // 4. Regenerate Weekly Review with inline confirmation
    await cdp.eval("document.querySelector('.weekly-review-card [data-action=\"regenerate\"]').click()");
    await cdp.waitFor("!document.querySelector('.weekly-review-card [data-confirm=\"regenerate\"]').hidden");
    const regenBar = await assertConfirmBarFits(cdp, '.weekly-review-card [data-confirm="regenerate"]');
    await cdp.eval("document.querySelector('.weekly-review-card [data-confirm-action=\"regenerate\"]').click()");
    await cdp.waitFor("document.querySelector('.weekly-review-title')?.textContent === 'Refreshed Weekly Synthesis'");

    assert.equal(
      await cdp.eval("document.querySelector('.weekly-review-card .outdated-badge') === null"),
      true
    );

    // 5. Delete Weekly Review with inline confirmation
    await cdp.eval("document.querySelector('.weekly-review-card [data-action=\"delete\"]').click()");
    await cdp.waitFor("!document.querySelector('.weekly-review-card [data-confirm=\"delete\"]').hidden");
    const reviewDeleteBar = await assertConfirmBarFits(cdp, '.weekly-review-card [data-confirm="delete"]');
    assert.notEqual(regenBar.barTone, reviewDeleteBar.barTone, "Regenerate must not share the trash (danger) tint");
    await cdp.eval("document.querySelector('.weekly-review-card [data-confirm-action=\"delete\"]').click()");
    await cdp.waitFor("document.querySelectorAll('.weekly-review-card').length === 0");
    assert.equal(
      fs.existsSync(path.join(journalsDir, ".weekly-reviews", ".trash", "2026-05-04.json")),
      true
    );
  } finally {
    if (cdp) cdp.close();
    if (chromeProc) chromeProc.kill();
    if (serverProc) serverProc.kill();
    mockLlama.close();
    await removeTestProfile(tempRoot);
  }
});

test("localhost admin UI generates QR pairing code, PWA handles ?pair= onboarding, and revocation works", async (t) => {
  const browserPath = findBrowser();
  if (!browserPath) {
    t.skip("No Chrome/Edge browser found on this machine.");
    return;
  }

  const serverBin = findServerBinary();
  const tempRoot = fs.mkdtempSync(path.join(os.tmpdir(), "nightly-pwa-pairing-"));
  const journalsDir = path.join(tempRoot, "journals");
  const chromeProfileDir = path.join(tempRoot, "chrome-profile");
  fs.mkdirSync(journalsDir, { recursive: true });
  fs.mkdirSync(chromeProfileDir, { recursive: true });

  const port = await getFreePort();
  const cdpPort = await getFreePort();
  const baseUrl = `http://127.0.0.1:${port}`;

  let serverProc = null;
  let chromeProc = null;
  let cdp = null;

  try {
    serverProc = spawn(serverBin, [], {
      env: {
        ...process.env,
        JOURNALS_DIR: journalsDir,
        BACKEND_HOST: "127.0.0.1",
        BACKEND_PORT: String(port),
        TLS_ENABLED: "false",
        MDNS_ENABLED: "false",
        TRAY_ENABLED: "false",
        WHISPER_SERVER_URL: "http://127.0.0.1:1",
        LLAMA_SERVER_URL: "http://127.0.0.1:1",
      },
      stdio: "ignore",
    });

    await waitForHttp(`${baseUrl}/health`);

    chromeProc = spawn(
      browserPath,
      [
        "--headless=new",
        "--disable-gpu",
        "--no-first-run",
        "--no-default-browser-check",
        `--remote-debugging-port=${cdpPort}`,
        `--user-data-dir=${chromeProfileDir}`,
        "about:blank",
      ],
      { stdio: "ignore" }
    );

    await waitForHttp(`http://127.0.0.1:${cdpPort}/json/version`);
    const targets = await (await fetch(`http://127.0.0.1:${cdpPort}/json/list`)).json();
    const pageTarget = targets.find((item) => item.type === "page");
    assert.ok(pageTarget, "Expected a Chrome page target");

    cdp = new CDPClient(pageTarget.webSocketDebuggerUrl);
    await cdp.connect();

    // Emulate iPhone 14 mobile viewport (390x844)
    await cdp.send("Emulation.setDeviceMetricsOverride", {
      width: 390,
      height: 844,
      deviceScaleFactor: 3,
      mobile: true,
    });

    // 1. Open localhost admin UI and generate a one-time QR pairing code
    await cdp.send("Page.navigate", { url: `${baseUrl}/admin` });
    await cdp.waitFor("document.getElementById('status-mdns')?.textContent.includes('nightly-journal.local')");
    assert.equal(
      await cdp.eval("document.getElementById('ca-mobileconfig-link')?.getAttribute('href')"),
      "/setup/ca.mobileconfig"
    );
    // Before any pairing code exists, no QR box, countdown, link box, or copy buttons render
    for (const id of ["qr-panel", "qr-countdown", "qr-pairing-url", "copy-url-btn", "copy-token-btn"]) {
      assert.equal(
        await cdp.eval(isRenderedExpr(id)),
        false,
        `Admin #${id} must not be rendered before a pairing code is generated`
      );
    }
    assert.deepEqual(await cdp.eval(LEAKED_HIDDEN_ELEMENTS_EXPR), []);

    // Sidecar status matches the PWA Settings vocabulary and semantic status styling
    await cdp.waitFor("document.getElementById('status-transcription').textContent !== '—'");
    const adminStatus = await cdp.eval(`(() => {
      const text = getComputedStyle(document.body).color;
      return {
        sidecars: ['status-transcription', 'status-processing'].map((id) => {
          const el = document.getElementById(id);
          return { text: el.textContent, status: el.dataset.status, styled: getComputedStyle(el).color !== text };
        }),
        overall: document.getElementById('overall-label').textContent,
        overallStatus: document.getElementById('overall-label').dataset.status,
        mentionsAdr: /ADR-\\d/.test(document.documentElement.textContent),
      };
    })()`);
    assert.deepEqual(adminStatus.sidecars, [
      { text: "Unavailable", status: "unavailable", styled: true },
      { text: "Unavailable", status: "unavailable", styled: true },
    ]);
    assert.equal(adminStatus.overall, "Degraded (sidecars unavailable)");
    assert.equal(adminStatus.overallStatus, "degraded");
    assert.equal(adminStatus.mentionsAdr, false, "Author-facing Admin copy must not reference internal ADRs");

    // The Admin UI shares the PWA's warm-amber accent and circular serif-italic "n" wordmark
    const adminBrand = await cdp.eval(`(() => {
      const mark = getComputedStyle(document.querySelector('.brand-mark'));
      return {
        accent: getComputedStyle(document.documentElement).getPropertyValue('--accent').trim(),
        primaryButton: getComputedStyle(document.getElementById('generate-qr-btn')).backgroundColor,
        markRadius: mark.borderRadius,
        markFontStyle: mark.fontStyle,
        markSerif: /Georgia/.test(mark.fontFamily),
      };
    })()`);
    assert.deepEqual(adminBrand, {
      accent: "#d9a687",
      primaryButton: "rgb(217, 166, 135)",
      markRadius: "50%",
      markFontStyle: "italic",
      markSerif: true,
    });

    await cdp.eval(`(() => {
      document.getElementById('device-label-input').value = 'Test iPhone';
      document.getElementById('pair-form').requestSubmit();
    })()`);
    await cdp.waitFor("!document.getElementById('qr-panel').hidden && Boolean(document.querySelector('#qr-svg-container svg'))");
    assert.equal(await cdp.eval(isRenderedExpr("qr-panel")), true);
    // On a narrow viewport the stacked QR box centres within the panel
    const qrCentering = await cdp.eval(`(() => {
      const panel = document.getElementById('qr-panel').getBoundingClientRect();
      const box = document.getElementById('qr-svg-container').getBoundingClientRect();
      return { panelCenter: panel.left + panel.width / 2, boxCenter: box.left + box.width / 2 };
    })()`);
    assert.ok(
      Math.abs(qrCentering.panelCenter - qrCentering.boxCenter) <= 1,
      `QR box centre ${qrCentering.boxCenter}px is off the panel centre ${qrCentering.panelCenter}px`
    );

    const pairingUrl = await cdp.eval("document.getElementById('qr-pairing-url').textContent");
    const parsedUrl = new URL(pairingUrl);
    const pairToken = parsedUrl.searchParams.get("pair");
    assert.ok(pairToken && pairToken.length > 20, `Expected pairing token in URL: ${pairingUrl}`);

    // 2. Navigate PWA to /?pair=<token> -> exchanges token, strips ?pair= from URL, shows journal app
    await cdp.send("Page.navigate", { url: `${baseUrl}/?pair=${encodeURIComponent(pairToken)}` });
    await cdp.waitFor(
      "window.location.search === '' && !document.getElementById('app-main').hidden && document.getElementById('auth-gate').hidden && document.getElementById('connection-label')?.textContent === 'Laptop online'"
    );
    const currentSearch = await cdp.eval("window.location.search");
    assert.equal(currentSearch, "", "Expected ?pair= query parameter to be stripped from URL");

    // 3. Reusing the same ?pair=<token> shows the pairing gate with an error message
    await cdp.send("Page.navigate", { url: `${baseUrl}/?pair=${encodeURIComponent(pairToken)}` });
    await cdp.waitFor("!document.getElementById('auth-gate').hidden && !document.getElementById('auth-gate-error').hidden");
    const reuseErr = await cdp.eval("document.getElementById('auth-gate-error').textContent");
    assert.match(reuseErr, /invalid|already used|expired/i);

    // 4. Return to localhost /admin -> see 'Test iPhone' listed and revoke it
    await cdp.send("Page.navigate", { url: `${baseUrl}/admin` });
    await cdp.waitFor("document.querySelectorAll('.device-row').length === 1");
    assert.equal(
      await cdp.eval("document.querySelector('.device-label')?.textContent"),
      "Test iPhone"
    );

    await cdp.eval("document.querySelector('.device-row .btn-danger').click()");
    await cdp.waitFor("document.querySelectorAll('.device-row').length === 0");
    assert.match(
      await cdp.eval("document.getElementById('devices-summary').textContent"),
      /No devices/i
    );
  } finally {
    if (cdp) cdp.close();
    if (chromeProc) chromeProc.kill();
    if (serverProc) serverProc.kill();
    await removeTestProfile(tempRoot);
  }
});

test("opt-in passphrase encryption, slug-free .enc migration, mobile PWA unlock/lock, and plaintext export", async (t) => {
  const browserPath = findBrowser();
  if (!browserPath) {
    t.skip("No Chrome/Edge browser found on this machine.");
    return;
  }

  const serverBin = findServerBinary();
  const tempRoot = fs.mkdtempSync(path.join(os.tmpdir(), "nightly-pwa-encryption-"));
  const journalsDir = path.join(tempRoot, "journals");
  const chromeProfileDir = path.join(tempRoot, "chrome-profile");
  fs.mkdirSync(journalsDir, { recursive: true });
  fs.mkdirSync(chromeProfileDir, { recursive: true });

  const seeded = writeEntryFixture(journalsDir, {
    createdAt: new Date(2026, 4, 10, 21, 30, 0),
    title: "Confidential Garden Thoughts",
    summary: "Planted lavender and felt calm after sunset.",
    mood: "grateful",
    tags: ["garden", "calm", "evening"],
    actionItems: ["Water seedlings tomorrow"],
    transcript: "Verbatim garden reflection that must be encrypted at rest.",
  });

  const port = await getFreePort();
  const cdpPort = await getFreePort();
  const baseUrl = `http://127.0.0.1:${port}`;
  const passphrase = "aurora-borealis-journal-key";

  let serverProc = null;
  let chromeProc = null;
  let cdp = null;

  try {
    serverProc = spawn(serverBin, [], {
      env: {
        ...process.env,
        JOURNALS_DIR: journalsDir,
        BACKEND_HOST: "127.0.0.1",
        BACKEND_PORT: String(port),
        TLS_ENABLED: "false",
        MDNS_ENABLED: "false",
        TRAY_ENABLED: "false",
        WHISPER_SERVER_URL: "http://127.0.0.1:1",
        LLAMA_SERVER_URL: "http://127.0.0.1:1",
      },
      stdio: "ignore",
    });

    await waitForHttp(`${baseUrl}/health`);

    chromeProc = spawn(
      browserPath,
      [
        "--headless=new",
        "--disable-gpu",
        "--no-first-run",
        "--no-default-browser-check",
        `--remote-debugging-port=${cdpPort}`,
        `--user-data-dir=${chromeProfileDir}`,
        "about:blank",
      ],
      { stdio: "ignore" }
    );

    await waitForHttp(`http://127.0.0.1:${cdpPort}/json/version`);
    const targets = await (await fetch(`http://127.0.0.1:${cdpPort}/json/list`)).json();
    const pageTarget = targets.find((item) => item.type === "page");
    assert.ok(pageTarget, "Expected a Chrome page target");

    cdp = new CDPClient(pageTarget.webSocketDebuggerUrl);
    await cdp.connect();

    await cdp.send("Emulation.setDeviceMetricsOverride", {
      width: 390,
      height: 844,
      deviceScaleFactor: 3,
      mobile: true,
    });

    // 1. Open localhost /admin, enable opt-in passphrase encryption & migrate
    await cdp.send("Page.navigate", { url: `${baseUrl}/admin` });
    await cdp.waitFor("!document.getElementById('vault-enable-panel').hidden");
    // On a narrow viewport every encryption form field spans the same width
    const enableFieldWidths = await cdp.eval(`
      ['enable-passphrase-input', 'enable-passphrase-confirm-input', 'enable-idle-lock-input']
        .map((id) => Math.round(document.getElementById(id).getBoundingClientRect().width))
    `);
    assert.ok(
      Math.max(...enableFieldWidths) - Math.min(...enableFieldWidths) <= 1,
      `Encryption fields have uneven widths: ${enableFieldWidths.join(", ")}px`
    );

    await cdp.eval(`(() => {
      document.getElementById('enable-passphrase-input').value = ${JSON.stringify(passphrase)};
      document.getElementById('enable-passphrase-confirm-input').value = ${JSON.stringify(passphrase)};
      document.getElementById('enable-idle-lock-input').value = '300';
      document.getElementById('enable-encryption-form').requestSubmit();
    })()`);

    await cdp.waitFor("!document.getElementById('vault-unlocked-panel').hidden");
    await cdp.waitFor("document.querySelectorAll('.export-entry-row').length === 1");
    assert.match(
      await cdp.eval("document.querySelector('.export-entry-row .device-meta').textContent"),
      / · Grateful$/,
      "Single-Entry export rows show Title Case Moods, matching the PWA Mood pills"
    );

    // Verify atomic migration on disk: no leftover plaintext Entry JSON, slug-free .enc exists
    const diskFiles = fs.readdirSync(journalsDir);
    const entryJsons = diskFiles.filter((f) => f.endsWith(".json") && f !== ".encryption.json");
    const encFiles = diskFiles.filter((f) => f.endsWith(".enc"));
    assert.equal(entryJsons.length, 0);
    assert.equal(encFiles.length, 1);
    assert.ok(encFiles[0].endsWith(`_${seeded.id.slice(0, 8)}.enc`));
    assert.ok(!encFiles[0].toLowerCase().includes("confidential"));
    assert.ok(!encFiles[0].toLowerCase().includes("garden"));

    // 2. Verify plaintext export links work while unlocked in encrypted mode
    const exportJsonRes = await fetch(`${baseUrl}/export?format=json`);
    assert.equal(exportJsonRes.status, 200);
    const exportJson = await exportJsonRes.json();
    assert.equal(exportJson.entry_count, 1);
    assert.equal(exportJson.entries[0].title, "Confidential Garden Thoughts");

    const exportPdfRes = await fetch(`${baseUrl}/entries/${seeded.id}/export?format=pdf`);
    assert.equal(exportPdfRes.status, 200);
    const pdfText = await exportPdfRes.text();
    assert.ok(pdfText.startsWith("%PDF-1.4\n"));
    assert.ok(pdfText.includes("Confidential Garden Thoughts"));

    await cdp.eval(`(async () => {
      const data = await (await fetch('/export')).text();
      const input = document.querySelector('#backup-file');
      window.selectBackup = () => {
        const transfer = new DataTransfer();
        transfer.items.add(new File([data], 'backup.json', {type:'application/json'}));
        input.files = transfer.files;
        document.querySelector('#backup-mode').value = 'merge';
        document.querySelector('#backup-preview').click();
      };
      selectBackup();
    })()`);
    await cdp.waitFor("!document.querySelector('#backup-confirm').hidden");
    await cdp.eval("document.querySelector('#backup-cancel').click()");
    assert.equal(await cdp.eval("document.querySelector('#backup-file').files.length"), 0);
    await cdp.eval("selectBackup()");
    await cdp.waitFor("!document.querySelector('#backup-confirm').hidden");
    await cdp.eval("document.querySelector('#backup-confirm').click()");
    await cdp.waitFor("document.querySelector('#backup-result').textContent.includes('Skipped 1')");

    // 3. Lock from /admin -> export controls hidden and /export returns 423 Locked
    await cdp.eval("document.getElementById('admin-lock-btn').click()");
    await cdp.waitFor("!document.getElementById('vault-unlock-panel').hidden && document.getElementById('export-controls').hidden");
    const lockedExportRes = await fetch(`${baseUrl}/export?format=json`);
    assert.equal(lockedExportRes.status, 423);

    // 4. Navigate to iOS PWA (/) while locked -> Unlock Gate shown, wrong passphrase rejected, right passphrase unlocks
    await cdp.send("Page.navigate", { url: `${baseUrl}/` });
    await cdp.waitFor("!document.getElementById('vault-gate').hidden && document.getElementById('app-main').hidden");
    assert.equal(await cdp.eval("document.querySelectorAll('.entry-card').length"), 0);

    await cdp.eval(`(() => {
      document.getElementById('vault-passphrase-input').value = 'wrong-passphrase-value';
      document.getElementById('vault-unlock-form').requestSubmit();
    })()`);
    await cdp.waitFor("!document.getElementById('vault-gate-error').hidden");
    assert.match(
      await cdp.eval("document.getElementById('vault-gate-error').textContent"),
      /incorrect passphrase/i
    );

    await cdp.eval(`(() => {
      document.getElementById('vault-passphrase-input').value = ${JSON.stringify(passphrase)};
      document.getElementById('vault-unlock-form').requestSubmit();
    })()`);
    await cdp.waitFor("document.getElementById('vault-gate').hidden && document.querySelectorAll('.entry-card').length === 1");
    assert.equal(
      await cdp.eval("document.querySelector('.entry-card-title').textContent"),
      "Confidential Garden Thoughts"
    );

    // 5. Explicitly lock from PWA Settings -> Unlock Gate reappears and zero secrets/entries in browser storage.
    // Opening Settings starts a vault status check; hold its ("unlocked") response until after
    // the lock so a stale status can't re-open the journal.
    await cdp.send("Fetch.enable", { patterns: [{ urlPattern: "*/vault/status", requestStage: "Response" }] });
    const statusPaused = cdp.waitForEvent("Fetch.requestPaused");
    await cdp.eval("document.querySelector('[data-tab=\"settings\"]').click()");
    const { requestId: staleStatusRequestId } = await statusPaused;
    await cdp.waitFor("!document.getElementById('pwa-lock-journal-btn').hidden");
    await cdp.eval("document.getElementById('pwa-lock-journal-btn').click()");
    await cdp.waitFor("!document.getElementById('vault-gate').hidden && document.getElementById('app-main').hidden");
    await cdp.send("Fetch.continueRequest", { requestId: staleStatusRequestId });
    await cdp.send("Fetch.disable");
    await new Promise((r) => setTimeout(r, 300));
    assert.equal(
      await cdp.eval("!document.getElementById('vault-gate').hidden && document.getElementById('app-main').hidden"),
      true,
      "A status response issued before the lock must not re-open the journal"
    );
    assert.equal(
      await cdp.eval("document.querySelectorAll('.mood-chart-point').length"),
      0,
      "Mood chart points (Entry titles) must not linger after lock"
    );

    const storageSnapshot = await cdp.eval(`JSON.stringify({
      ls: Object.entries(localStorage),
      ss: Object.entries(sessionStorage),
      domEntries: document.querySelectorAll('.entry-card').length,
    })`);
    assert.ok(!storageSnapshot.includes(passphrase), "Passphrase must never be persisted in browser storage");
    assert.ok(!storageSnapshot.includes("Confidential Garden Thoughts"), "Entry titles must not linger after lock");
    assert.equal(JSON.parse(storageSnapshot).domEntries, 0);
  } finally {
    if (cdp) cdp.close();
    if (chromeProc) chromeProc.kill();
    if (serverProc) serverProc.kill();
    await removeTestProfile(tempRoot);
  }
});

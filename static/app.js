// Dashboard for rust-rl-task-api — vanilla JS, same-origin fetch calls.
// No build step; served by the API binary itself from `static/`.

const $ = (id) => document.getElementById(id);

// The demo key lives in sessionStorage for this tab only — never persisted to
// disk, never shown back to the user, sent as X-Api-Key on every call.
const KEY_STORAGE = "rust-rl-api-key";

function storedKey() {
  return sessionStorage.getItem(KEY_STORAGE);
}

function updateKeyStatus() {
  const el = $("key-status");
  if (!el) return;
  const has = !!storedKey();
  el.textContent = has ? "API key set for this tab" : "no API key set";
  el.className = has ? "badge ok" : "badge unknown";
}

// Prompt once for a mutating action; an empty/cancelled prompt aborts it.
function ensureKey() {
  let key = storedKey();
  if (key) return key;
  const entered = window.prompt("Enter the demo API key for writes (kept in this tab only):");
  if (!entered || !entered.trim()) return null;
  key = entered.trim();
  sessionStorage.setItem(KEY_STORAGE, key);
  updateKeyStatus();
  return key;
}

async function api(path, opts = {}) {
  const headers = { "Content-Type": "application/json" };
  const key = storedKey();
  if (key) headers["X-Api-Key"] = key;
  const res = await fetch(path, { ...opts, headers: { ...headers, ...(opts.headers || {}) } });
  const text = await res.text();
  let body = null;
  try { body = JSON.parse(text); } catch { body = text; }
  if (res.status === 401) {
    // Wrong or missing key: forget it so the next attempt prompts again.
    sessionStorage.removeItem(KEY_STORAGE);
    updateKeyStatus();
    throw new Error("API key missing or incorrect — enter the demo key and try again.");
  }
  if (!res.ok) {
    const msg = body && body.error ? body.error : `${res.status} ${res.statusText}`;
    throw new Error(msg);
  }
  return body;
}

function esc(s) {
  return String(s ?? "").replace(/[&<>"']/g, (c) => ({
    "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;",
  }[c]));
}

function fmtDate(iso) {
  return iso ? new Date(iso).toLocaleString() : "—";
}

// --- health ---------------------------------------------------------------

async function refreshHealth() {
  const hb = $("health-badge"), rb = $("ready-badge");
  try {
    await api("/health");
    hb.textContent = "ok"; hb.className = "badge ok";
  } catch (e) {
    hb.textContent = "down"; hb.className = "badge bad";
    $("health-detail").textContent = String(e.message || e);
    return;
  }
  try {
    await api("/ready");
    rb.textContent = "ready"; rb.className = "badge ok";
    $("health-detail").textContent = "";
  } catch (e) {
    rb.textContent = "db error"; rb.className = "badge bad";
    $("health-detail").textContent = String(e.message || e);
  }
}

// --- task list ------------------------------------------------------------

let claimedId = null;

async function refreshList() {
  const status = $("filter-status").value;
  const kind = $("filter-kind").value.trim();
  const qs = new URLSearchParams({ limit: "100" });
  if (status) qs.set("status", status);
  if (kind) qs.set("kind", kind);
  try {
    const data = await api(`/tasks?${qs}`);
    $("task-count").textContent = `(${data.total} total)`;
    $("list-msg").textContent = "";
    const tb = document.querySelector("#task-table tbody");
    tb.innerHTML = data.tasks.map((t) => `
      <tr>
        <td><strong>${esc(t.title)}</strong><br><span class="muted">${esc(t.id.slice(0, 8))}…</span></td>
        <td>${esc(t.kind)}</td>
        <td>${t.priority}</td>
        <td><span class="status-${esc(t.status)}">${esc(t.status)}</span></td>
        <td>${esc(t.worker_id ?? "—")}</td>
        <td>${t.score == null ? "—" : Number(t.score).toFixed(2)}</td>
        <td>${t.attempts}/${t.max_attempts}</td>
        <td>${fmtDate(t.next_retry_at)}</td>
        <td class="row-actions">
          <button data-act="show" data-id="${t.id}">details</button>
          <button data-act="retry" data-id="${t.id}">retry</button>
          <button data-act="delete" data-id="${t.id}">delete</button>
        </td>
      </tr>`).join("") || `<tr><td colspan="9" class="muted">No tasks match.</td></tr>`;
  } catch (e) {
    $("list-msg").textContent = `Could not load tasks: ${e.message}`;
  }
}

document.querySelector("#task-table tbody").addEventListener("click", async (ev) => {
  const btn = ev.target.closest("button[data-act]");
  if (!btn) return;
  const { act, id } = btn.dataset;
  if ((act === "retry" || act === "delete") && !ensureKey()) {
    $("list-msg").textContent = "Enter the demo API key to change tasks.";
    return;
  }
  try {
    if (act === "show") {
      const t = await api(`/tasks/${id}`);
      $("claimed-json").textContent = JSON.stringify(t, null, 2);
      $("claimed-box").classList.remove("hidden");
      $("eval-box").classList.add("hidden");
      claimedId = t.id;
      window.scrollTo({ top: $("claimed-box").offsetTop - 20, behavior: "smooth" });
    } else if (act === "retry") {
      await api(`/tasks/${id}/retry`, { method: "POST" });
      refreshList();
    } else if (act === "delete") {
      if (confirm("Delete this task?")) {
        await api(`/tasks/${id}`, { method: "DELETE" });
        refreshList();
      }
    }
  } catch (e) {
    $("list-msg").textContent = `Action failed: ${e.message}`;
  }
});

// --- create ---------------------------------------------------------------

$("create-form").addEventListener("submit", async (ev) => {
  ev.preventDefault();
  let payload;
  try {
    payload = JSON.parse($("f-payload").value);
  } catch {
    $("create-msg").textContent = "Payload is not valid JSON.";
    return;
  }
  if (!ensureKey()) {
    $("create-msg").textContent = "Enter the demo API key to create tasks.";
    return;
  }
  try {
    const t = await api("/tasks", {
      method: "POST",
      body: JSON.stringify({
        title: $("f-title").value.trim(),
        kind: $("f-kind").value.trim(),
        priority: parseInt($("f-priority").value, 10) || 0,
        max_attempts: parseInt($("f-max-attempts").value, 10) || 3,
        payload,
      }),
    });
    $("create-msg").textContent = `Created ${t.id.slice(0, 8)}… (${t.status})`;
    refreshList();
  } catch (e) {
    $("create-msg").textContent = `Create failed: ${e.message}`;
  }
});

// --- worker: claim / evaluate / complete / fail ---------------------------

$("claim-btn").addEventListener("click", async () => {
  const workerId = $("worker-id").value.trim();
  if (!workerId) { $("claim-msg").textContent = "Worker id must not be empty."; return; }
  if (!ensureKey()) {
    $("claim-msg").textContent = "Enter the demo API key to claim tasks.";
    return;
  }
  try {
    const t = await api("/tasks/claim", {
      method: "POST",
      body: JSON.stringify({ worker_id: workerId }),
    });
    claimedId = t.id;
    $("claimed-json").textContent = JSON.stringify(t, null, 2);
    $("claimed-box").classList.remove("hidden");
    $("eval-box").classList.add("hidden");
    $("claim-msg").textContent = `Claimed "${t.title}" (attempt ${t.attempts}).`;
    $("worker-msg").textContent = "";
    refreshList();
  } catch (e) {
    $("claim-msg").textContent = `Nothing to claim: ${e.message}`;
  }
});

function readResult() {
  try {
    return JSON.parse($("result-json").value);
  } catch {
    $("worker-msg").textContent = "Result is not valid JSON.";
    return null;
  }
}

function renderEval(ev) {
  $("eval-score").textContent = Number(ev.score).toFixed(2);
  $("eval-passed").textContent = `${ev.passed}/${ev.total} checks passed`;
  document.querySelector("#eval-table tbody").innerHTML = ev.checks.map((c) => `
    <tr>
      <td><code>${esc(c.name)}</code></td>
      <td class="${c.passed ? "pass" : "fail"}">${c.passed ? "pass" : "fail"}</td>
      <td>${c.weight}</td>
      <td>${esc(c.detail)}</td>
    </tr>`).join("");
  $("eval-box").classList.remove("hidden");
}

$("evaluate-btn").addEventListener("click", async () => {
  if (!claimedId) { $("worker-msg").textContent = "Claim or open a task first."; return; }
  if (!ensureKey()) {
    $("worker-msg").textContent = "Enter the demo API key to use the worker actions.";
    return;
  }
  const result = readResult();
  if (result === null) return;
  try {
    const ev = await api(`/tasks/${claimedId}/evaluate`, {
      method: "POST",
      body: JSON.stringify({ result }),
    });
    renderEval(ev);
    $("worker-msg").textContent = "Evaluated (task state unchanged).";
  } catch (e) {
    $("worker-msg").textContent = `Evaluate failed: ${e.message}`;
  }
});

$("complete-btn").addEventListener("click", async () => {
  if (!claimedId) { $("worker-msg").textContent = "Claim or open a task first."; return; }
  if (!ensureKey()) {
    $("worker-msg").textContent = "Enter the demo API key to use the worker actions.";
    return;
  }
  const result = readResult();
  if (result === null) return;
  try {
    const t = await api(`/tasks/${claimedId}/complete`, {
      method: "POST",
      body: JSON.stringify({ result, worker_id: $("worker-id").value.trim() || undefined }),
    });
    $("worker-msg").textContent = `Completed with score ${t.score}.`;
    $("claimed-json").textContent = JSON.stringify(t, null, 2);
    refreshList();
  } catch (e) {
    $("worker-msg").textContent = `Complete failed: ${e.message}`;
  }
});

$("fail-btn").addEventListener("click", async () => {
  if (!claimedId) { $("worker-msg").textContent = "Claim or open a task first."; return; }
  if (!ensureKey()) {
    $("worker-msg").textContent = "Enter the demo API key to use the worker actions.";
    return;
  }
  try {
    const t = await api(`/tasks/${claimedId}/fail`, {
      method: "POST",
      body: JSON.stringify({ worker_id: $("worker-id").value.trim() || undefined }),
    });
    $("worker-msg").textContent = `Marked failed → ${t.status}` +
      (t.next_retry_at ? `, retryable after ${fmtDate(t.next_retry_at)}` : " (terminal)");
    $("claimed-json").textContent = JSON.stringify(t, null, 2);
    refreshList();
  } catch (e) {
    $("worker-msg").textContent = `Fail failed: ${e.message}`;
  }
});

// --- API key (session-only) ----------------------------------------------

$("key-set").addEventListener("click", () => {
  const entered = window.prompt("Enter the demo API key for writes (kept in this tab only):");
  if (!entered || !entered.trim()) return;
  sessionStorage.setItem(KEY_STORAGE, entered.trim());
  updateKeyStatus();
});

$("key-clear").addEventListener("click", () => {
  sessionStorage.removeItem(KEY_STORAGE);
  updateKeyStatus();
});

// --- wiring ---------------------------------------------------------------

$("refresh-btn").addEventListener("click", () => { refreshHealth(); refreshList(); });
$("filter-status").addEventListener("change", refreshList);
$("filter-kind").addEventListener("change", refreshList);

setInterval(() => {
  if ($("auto-refresh").checked) { refreshHealth(); refreshList(); }
}, 5000);

updateKeyStatus();
refreshHealth();
refreshList();

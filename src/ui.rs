//! Embedded web dashboard (port of Remembra's `src/ui`, reduced to a single
//! self-contained page served at `/ui`).
//!
//! No build step, no external assets: the page talks to the same `/api/v1`
//! endpoints the CLI does and stores the API key (when configured) in
//! sessionStorage.

/// The dashboard page.
pub const INDEX_HTML: &str = r#"<!doctype html>
<html lang="en" data-theme="dark">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="color-scheme" content="dark light">
<title>Remembera — memory dashboard</title>
<link rel="icon" type="image/svg+xml" href="data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 512 512'%3E%3Crect x='16' y='16' width='480' height='480' rx='112' fill='%230f1116'/%3E%3Cg fill='none' stroke='%23d4af37' stroke-width='32' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M170 372V150q0-10 10-10h72c48 0 76 22 76 50s-28 50-76 50h-82'/%3E%3Cpath d='M246 240l84 132'/%3E%3C/g%3E%3Cg fill='%23d4af37'%3E%3Ccircle cx='170' cy='140' r='24'/%3E%3Ccircle cx='328' cy='190' r='26'/%3E%3Ccircle cx='170' cy='372' r='24'/%3E%3Ccircle cx='330' cy='372' r='24'/%3E%3Ccircle cx='238' cy='190' r='16'/%3E%3C/g%3E%3C/svg%3E">
<style>
:root { --bg:#0f1116; --panel:#171a22; --line:#262b36; --text:#e6e9ef; --muted:#8b93a7; --accent:#d4af37; --ok:#3fb950; --err:#f85149; }
* { box-sizing:border-box; }
body { margin:0; font:14px/1.5 -apple-system,BlinkMacSystemFont,"Segoe UI",Roboto,sans-serif; background:var(--bg); color:var(--text); }
header { display:flex; align-items:center; gap:12px; padding:12px 20px; border-bottom:1px solid var(--line); }
header h1 { font-size:16px; margin:0; letter-spacing:.02em; }
header .badge { font-size:11px; padding:2px 8px; border:1px solid var(--line); border-radius:999px; color:var(--muted); }
main { max-width:1100px; margin:0 auto; padding:18px 20px; display:grid; gap:16px; }
.row { display:flex; gap:8px; flex-wrap:wrap; align-items:center; }
input, select, textarea, button { font:inherit; color:var(--text); background:var(--panel); border:1px solid var(--line); border-radius:8px; padding:8px 10px; }
button { cursor:pointer; }
button.primary { background:var(--accent); color:#111; border-color:var(--accent); font-weight:600; }
.panel { background:var(--panel); border:1px solid var(--line); border-radius:10px; padding:14px; }
h2 { font-size:13px; text-transform:uppercase; letter-spacing:.08em; color:var(--muted); margin:0 0 10px; }
.memory { border-top:1px solid var(--line); padding:10px 0; }
.memory:first-child { border-top:0; }
.memory .meta { color:var(--muted); font-size:12px; }
.tag { display:inline-block; font-size:11px; padding:1px 7px; margin:1px 4px 1px 0; border-radius:999px; background:#222736; color:#b9c2d6; }
pre { margin:0; white-space:pre-wrap; word-break:break-word; }
.muted { color:var(--muted); }
.err { color:var(--err); }
.ok { color:var(--ok); }
</style>
</head>
<body>
<header>
  <svg width='26' height='26' viewBox='0 0 512 512' aria-hidden='true'><rect x='16' y='16' width='480' height='480' rx='112' fill='#171a22' stroke='#2b3140' stroke-width='6'/><g fill='none' stroke='#d4af37' stroke-width='32' stroke-linecap='round' stroke-linejoin='round'><path d='M170 372V150q0-10 10-10h72c48 0 76 22 76 50s-28 50-76 50h-82'/><path d='M246 240l84 132'/></g><g fill='#d4af37'><circle cx='170' cy='140' r='24'/><circle cx='328' cy='190' r='26'/><circle cx='170' cy='372' r='24'/><circle cx='330' cy='372' r='24'/><circle cx='238' cy='190' r='16'/></g></svg>
  <h1>Remembera</h1>
  <span class="badge" id="status">connecting…</span>
  <span style="flex:1"></span>
  <input id="api-key" type="password" placeholder="API key (if configured)" style="width:200px">
</header>
<main>
  <section class="panel">
    <h2>Search</h2>
    <div class="row">
      <input id="q" placeholder="Search memories…" style="flex:1; min-width:220px">
      <select id="q-type"><option value="">all types</option></select>
      <button id="search-btn" class="primary">Search</button>
    </div>
    <div id="results" style="margin-top:10px"></div>
  </section>

  <section class="panel">
    <h2>Store a memory</h2>
    <div class="row">
      <select id="s-type"></select>
      <input id="s-scope" placeholder="scope (global)" style="width:140px">
      <input id="s-tags" placeholder="tags, comma separated" style="flex:1; min-width:160px">
    </div>
    <div class="row" style="margin-top:8px">
      <textarea id="s-content" rows="2" placeholder="Memory content…" style="flex:1"></textarea>
      <button id="store-btn" class="primary">Store</button>
    </div>
    <div id="store-out" class="muted" style="margin-top:6px"></div>
  </section>

  <section class="panel">
    <h2>Health</h2>
    <pre id="health" class="muted">…</pre>
  </section>
</main>
<script>
const TYPES = ["fact","preference","decision","constraint","instruction","role","entity","relationship","event","history","observation","lesson","pattern","insight"];
const $ = (id) => document.getElementById(id);
for (const t of TYPES) {
  for (const sel of [$("q-type"), $("s-type")]) {
    const o = document.createElement("option"); o.value = t; o.textContent = t; sel.appendChild(o);
  }
}
$("s-type").value = "fact";
$("api-key").value = sessionStorage.getItem("remembera-key") || "";
$("api-key").addEventListener("change", () => sessionStorage.setItem("remembera-key", $("api-key").value));

function headers(extra = {}) {
  const h = { "content-type": "application/json", ...extra };
  const key = $("api-key").value.trim();
  if (key) h["authorization"] = "Bearer " + key;
  return h;
}
async function api(path, opts = {}) {
  const res = await fetch(path, { ...opts, headers: headers(opts.headers) });
  const body = await res.json().catch(() => ({}));
  if (!res.ok) throw new Error((body.error && body.error.message) || res.statusText);
  return body;
}
function esc(s) { return String(s ?? "").replace(/[&<>"']/g, (c) => ({"&":"&amp;","<":"&lt;",">":"&gt;","\"":"&quot;","'":"&#39;"}[c])); }
function renderMemories(memories, target) {
  if (!memories.length) { target.innerHTML = '<div class="muted">No memories.</div>'; return; }
  target.innerHTML = memories.map((m) => `
    <div class="memory">
      <div class="meta">${esc(m.type)} · ${esc(m.scope)} · trust ${esc(m.trust)} · ${esc(m.id)}</div>
      <div>${esc(m.content)}</div>
      <div>${(m.tags || []).map((t) => `<span class="tag">${esc(t)}</span>`).join("")}</div>
    </div>`).join("");
}
async function doSearch() {
  const q = $("q").value.trim();
  const type = $("q-type").value;
  try {
    if (!q) {
      const data = await api("/api/v1/memories?limit=50");
      renderMemories(data.memories || [], $("results"));
      return;
    }
    const params = new URLSearchParams({ q, limit: "20" });
    if (type) params.set("type", type);
    const data = await api("/api/v1/memories/search?" + params.toString());
    renderMemories((data.hits || []).map((h) => h.memory), $("results"));
  } catch (e) { $("results").innerHTML = `<div class="err">${esc(e.message)}</div>`; }
}
async function doStore() {
  const content = $("s-content").value.trim();
  if (!content) { $("store-out").textContent = "content is required"; return; }
  const tags = $("s-tags").value.split(",").map((s) => s.trim()).filter(Boolean);
  const body = { type: $("s-type").value, content, tags };
  const scope = $("s-scope").value.trim();
  if (scope) body.scope = scope;
  try {
    const data = await api("/api/v1/memories", { method: "POST", body: JSON.stringify(body) });
    $("store-out").innerHTML = `<span class="ok">stored ${esc(data.memory.id)}</span>`;
    $("s-content").value = "";
    doSearch();
  } catch (e) { $("store-out").innerHTML = `<span class="err">${esc(e.message)}</span>`; }
}
async function refreshHealth() {
  try {
    const [live, ready] = await Promise.all([
      api("/health/live").catch(() => null),
      api("/api/v1/health/ready").catch(() => null),
    ]);
    $("status").textContent = ready && ready.status === "ok" ? "ready" : (live ? "live" : "offline");
    $("health").textContent = JSON.stringify({ live, ready }, null, 2);
  } catch {
    $("status").textContent = "offline";
  }
}
$("search-btn").addEventListener("click", doSearch);
$("q").addEventListener("keydown", (e) => { if (e.key === "Enter") doSearch(); });
$("store-btn").addEventListener("click", doStore);
refreshHealth();
doSearch();
</script>
</body>
</html>
"#;

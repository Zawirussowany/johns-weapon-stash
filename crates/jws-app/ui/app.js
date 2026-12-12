// John's Weapon Stash: the screens. Every action goes to the Rust side (src/main.rs).
'use strict';

const T = window.__TAURI__;
const invoke = T.core.invoke;

const S = {
  view: 'stash', // stash | review | install | settings
  state: null,
  parcel: null,
  gunIndex: 0,
  variant: '',
  form: { name: '', label: '', description: '' },
  importing: false,
  dragging: false,
  editing: null,
  install: { running: false, steps: [], result: null, error: null },
  keys: { phase: 'idle', found: 0, error: '' }, // idle | preparing | waiting | done
  // the AI helper: Ollama's models (null = not looked yet), the key check's result, the last answer,
  // and the AI fix of the open parcel
  ai: { models: null, modelsError: '', keyNote: '', advice: null, fix: null },
  // the developer's debug switch: taps on the version number, and the password field
  debug: { taps: [], ask: false, note: '' },
};

const $ = (sel) => document.querySelector(sel);
const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);
const fmt = (n) => (Number.isInteger(n) ? String(n) : String(Math.round(n * 100) / 100));
const plural = (n, w) => `${n} ${w}${n === 1 ? '' : 's'}`;

// ------------------------------------------------------------------ drawings

const CHECK = (c = '#1E1A15') =>
  `<svg viewBox="0 0 16 16" width="15" height="15" fill="none" stroke="${c}" stroke-width="2.2" aria-hidden="true"><path d="M3 8.5 L6.5 12 L13 4.5"/></svg>`;
const DASH = `<svg viewBox="0 0 16 16" width="15" height="15" fill="none" stroke="#4A4136" stroke-width="2" aria-hidden="true"><path d="M3 8 H13"/></svg>`;
const ARROW = `<svg viewBox="0 0 40 24" width="40" height="24" fill="none" stroke="#1E1A15" stroke-width="1.8" aria-hidden="true"><path d="M2 12 H36 M28 4 L36 12 L28 20"/></svg>`;
const CRATE = `<svg viewBox="0 0 120 92" width="116" height="90" aria-hidden="true" fill="none" stroke="#1E1A15" stroke-width="2" stroke-linejoin="round">
  <path d="M10 30 L60 14 L110 30 L60 46 Z"/><path d="M10 30 V70 L60 86 V46"/><path d="M110 30 V70 L60 86"/>
  <path d="M10 50 L60 66 L110 50" stroke-width="1.3"/><path d="M35 38 V78 M85 38 V78" stroke-width="1.2"/>
  <path d="M42 22 L78 34" stroke-width="1.2"/></svg>`;
const LONG_GUN = (ink = '#1E1A15', label = 'Engraving of a long gun') =>
  `<svg viewBox="0 0 320 110" width="100%" height="86" role="img" aria-label="${label}" fill="none" stroke="${ink}" stroke-width="1.6" stroke-linejoin="round" stroke-linecap="round">
  <path d="M10 58 L90 44 L100 44 L104 52 L100 60 L20 76 Z"/><rect x="100" y="42" width="56" height="14" rx="2"/>
  <path d="M130 56 L136 66"/><circle cx="137" cy="68" r="3"/><path d="M110 56 Q112 67 124 67" stroke-width="1.2"/>
  <path d="M156 52 L252 52 L248 58 L156 58 Z"/><rect x="156" y="44" width="120" height="8"/>
  <rect x="276" y="45" width="34" height="5"/><rect x="304" y="41" width="2" height="4"/></svg>`;
const HAND_GUN = (ink = '#1E1A15', label = 'Engraving of a handgun') =>
  `<svg viewBox="0 0 240 120" width="100%" height="86" role="img" aria-label="${label}" fill="none" stroke="${ink}" stroke-width="1.6" stroke-linejoin="round" stroke-linecap="round">
  <path d="M52 38 H140 V54 H52 Z"/><rect x="140" y="40" width="84" height="9" rx="1"/><rect x="218" y="34" width="3" height="6"/>
  <rect x="76" y="44" width="40" height="22" rx="4"/><path d="M84 44 V66 M96 44 V66 M108 44 V66" stroke-width="1"/>
  <path d="M52 54 L52 66 Q50 74 44 82 L30 104 Q26 110 18 108 L12 104 Q8 99 12 94 L34 62 L38 54"/>
  <path d="M66 66 Q68 80 84 78" stroke-width="1.2"/><path d="M74 64 L77 74"/><path d="M54 38 L46 28 L56 26 L62 38"/></svg>`;
// ------------------------------------------------------------------ TUNE IT

const FIRE_RATES = [[1, 'As the mod made it'], [1.25, '1¼ times as fast'], [1.5, '1½ times as fast'], [2, 'Twice as fast'], [3, 'Three times as fast']];
const RELOAD_RATES = [[1, 'As the mod made it'], [1.25, '1¼ times as fast'], [1.5, '1½ times as fast'], [2, 'Twice as fast']];
const DEFAULT_TUNE = { fireRate: 1, reloadRate: 1, animations: null };

const gunName = (w) => S.state?.vanillaGuns?.find((v) => v.weapon === w)?.name || w;
const isTuned = (t) => !!t && (t.fireRate !== 1 || t.reloadRate !== 1 || !!t.animations);

function tuneText(t) {
  const out = [];
  const say = (r) => (FIRE_RATES.find(([v]) => v === r) || [r, `${r} times as fast`])[1].toLowerCase();
  if (t.fireRate !== 1) out.push(`fires ${say(t.fireRate)}`);
  if (t.reloadRate !== 1) out.push(`reloads ${say(t.reloadRate)}`);
  if (t.animations) out.push(`the ${gunName(t.animations)}'s animations`);
  return out.join(' · ');
}

// the three TUNE IT choices; ids start with `prefix`, review fields also carry data-tune
function tuneFields(t, g, prefix, live) {
  const opt = (list, cur) => list.map(([v, text]) => `<option value="${v}" ${v === cur ? 'selected' : ''}>${esc(text)}</option>`).join('');
  const kin = (S.state?.vanillaGuns || []).filter((v) => v.hand === g.hand && v.weapon !== g.baseWeapon);
  const anims = `<option value="" ${t.animations ? '' : 'selected'}>The ${esc(g.baseName)}'s, as made</option>` +
    kin.map((v) => `<option value="${esc(v.weapon)}" ${t.animations === v.weapon ? 'selected' : ''}>The ${esc(v.name)}'s</option>`).join('');
  const d = (k) => (live ? `data-tune="${k}"` : '');
  return `<div class="tune-grid">
      <div class="field"><label for="${prefix}-fire">FIRE RATE</label><select id="${prefix}-fire" ${d('fireRate')}>${opt(FIRE_RATES, t.fireRate)}</select></div>
      <div class="field"><label for="${prefix}-reload">RELOAD SPEED</label><select id="${prefix}-reload" ${d('reloadRate')}>${opt(RELOAD_RATES, t.reloadRate)}</select></div>
      <div class="field wide"><label for="${prefix}-anim">ANIMATIONS</label><select id="${prefix}-anim" ${d('animations')}>${anims}</select>
        <span class="hint">Another gun's animations can hide parts of some models, or put the hands in the wrong place. If it looks wrong in game, switch back here and install again.</span></div>
    </div>`;
}

const readTune = (prefix) => ({
  fireRate: Number($(`#${prefix}-fire`).value),
  reloadRate: Number($(`#${prefix}-reload`).value),
  animations: $(`#${prefix}-anim`).value || null,
});

// ------------------------------------------------------------------ the AI helper

async function loadAiModels() {
  S.ai.models = null;
  S.ai.modelsError = '';
  if (S.view === 'settings') render();
  try {
    S.ai.models = await invoke('ai_models');
  } catch (e) {
    S.ai.models = [];
    S.ai.modelsError = String(e);
  }
  if (S.view === 'settings') render();
}

async function askAi() {
  const id = S.parcel?.id;
  if (!id) return;
  S.ai.advice = { parcel: id, busy: true, error: '', result: null };
  render();
  let next;
  try {
    next = { parcel: id, busy: false, error: '', result: await invoke('ai_advice', { parcel: id }) };
  } catch (e) {
    next = { parcel: id, busy: false, error: String(e), result: null };
  }
  // the player may have moved on to another mod meanwhile
  if (S.ai.advice?.parcel !== id || S.parcel?.id !== id) return;
  S.ai.advice = next;
  if (S.view === 'review') render();
}

// kind: 'variant' while a version is being picked, else 'names'
function aiBox(kind) {
  const set = S.state.settings;
  if (set.aiMode === 'off') return '';
  const a = S.ai.advice?.parcel === S.parcel.id ? S.ai.advice : null;
  const button = (act, text, off = false) => `<div><button type="button" class="btn btn-ghost btn-small" data-act="${act}" ${off ? 'disabled' : ''}>${text}</button></div>`;
  let body;
  if (a?.busy) {
    body = `<div class="busy"><span class="spinner"></span>READING THE README…</div>`;
  } else if (a?.error) {
    body = `<p class="hint" style="margin:0" role="alert">${esc(a.error)}</p>${button('ai-ask', 'TRY AGAIN')}`;
  } else if (a?.result) {
    const r = a.result;
    if (kind === 'variant') {
      body = r.variant
        ? `<p style="margin:0">Use <b>${esc(r.variant)}</b>${r.variantReason ? ` — ${esc(r.variantReason)}` : ''}</p>${button('ai-use-variant', S.variant === r.variant ? 'PICKED' : 'PICK THIS ONE', S.variant === r.variant)}`
        : `<p style="margin:0">The readme doesn't say which version to use.</p>`;
    } else {
      const g = r.guns[S.gunIndex] || {};
      const same = (!g.name || g.name === S.form.name) && (!g.label || g.label === S.form.label);
      body = g.name || g.label
        ? `<dl class="facts">${g.name ? `<dt>WEAPON NAME</dt><dd>${esc(g.name)}</dd>` : ''}${g.label ? `<dt>IN THE WHEEL</dt><dd>${esc(g.label)}</dd>` : ''}</dl>${button('ai-use-names', same ? 'IN USE' : 'USE THESE NAMES', same)}`
        : `<p style="margin:0">It couldn't tell what the gun is called.</p>`;
    }
    // the note is the readme's own words (the app drops anything the readme doesn't say)
    if (r.note) body += `<p style="margin:0"><span class="muted">From the readme:</span> “${esc(r.note)}”</p>`;
    body += `<span class="hint">Suggested by ${esc(r.by)}${r.readmeCut ? ', which had room for only the start of the readme' : ''}. It can be wrong, so check before you use it.</span>`;
  } else {
    const who = set.aiMode === 'local' ? `your local model${set.ollamaModel ? ` (${set.ollamaModel})` : ''}` : S.state.aiOnlineModel;
    const what = kind === 'variant' ? 'which version to use' : 'names for the gun';
    const cost = set.aiMode === 'hosted' ? ' This sends them to Anthropic, and your account pays, usually a cent or two.' : '';
    body = `<p style="margin:0">Let ${esc(who)} read the readme and file names and suggest ${what}.${cost}</p>${button('ai-ask', 'ASK THE AI HELPER')}`;
  }
  return `<section class="box ai-box" aria-live="polite"><h3>AI HELPER</h3>${body}</section>`;
}

// ------------------------------------------------------------------ the AI fix

const fileName = (p) => String(p).split(/[\\/]/).pop();
const KIND = { nexus_permissions: "a mod page's permissions", author_message: 'a message from the author', other: "neither a mod page's permissions nor a message from the author" };
const PERM = { granted: 'allows changes with AI', denied: "doesn't allow changes with AI", not_shown: 'says nothing about AI' };

// the AI fix of the open parcel: the box ticked, the proof, and what the last try gave
function fixState() {
  if (!S.ai.fix || S.ai.fix.parcel !== S.parcel?.id) {
    S.ai.fix = { parcel: S.parcel?.id, busy: false, step: '', error: '', verdict: null, confirmed: false, proofPath: '', proofText: '' };
  }
  return S.ai.fix;
}

// ready when the box is ticked and the permission is shown (or was accepted, or the debug switch is on)
function fixReady() {
  const f = fixState();
  return f.confirmed && !f.busy && (S.parcel.hasPermission || S.state.debug || !!f.proofPath || !!f.proofText.trim());
}

async function aiFix() {
  const p = S.parcel;
  if (!p || !fixReady()) return;
  const f = fixState();
  Object.assign(f, { busy: true, error: '', verdict: null, step: p.hasPermission || S.state.debug ? 'THE AI IS WORKING ON THE MOD…' : "CHECKING THE AUTHOR'S PERMISSION…" });
  render();
  let r = null;
  try {
    r = await invoke('ai_fix', { parcel: p.id, confirmed: f.confirmed, proofPath: f.proofPath || null, proofText: f.proofText.trim() || null });
  } catch (e) {
    f.error = String(e);
  }
  f.busy = false;
  // the player may have closed the mod meanwhile
  if (S.parcel?.id !== p.id) return;
  if (r?.parcel) {
    openParcel(r.parcel);
    S.parcel.verdict = r.verdict;
  } else if (r) {
    f.verdict = r.verdict;
  }
  if (S.view === 'review') render();
}

function aiFixBox(p) {
  const set = S.state.settings;
  const box = (body) => `<section class="box ai-box" aria-live="polite"><h3>AI FIX</h3>${body}</section>`;
  if (set.aiMode === 'off') {
    return box(`<p style="margin:0">The AI helper can try to fix mods like this one, with the author's permission. Turn it on in Settings, then drop the mod again.</p>`);
  }
  const f = fixState();
  if (f.busy) return box(`<div class="busy"><span class="spinner"></span>${esc(f.step)}</div><span class="hint">This can take a few minutes.</span>`);
  const local = set.aiMode === 'local';
  const who = local ? `your local model${set.ollamaModel ? ` (${set.ollamaModel})` : ''}` : S.state.aiOnlineModel;
  const checked = p.hasPermission || S.state.debug;
  let proof;
  if (p.hasPermission) {
    proof = `<p class="hint" style="margin:0">The author's permission was accepted for this mod.</p>`;
  } else if (S.state.debug) {
    proof = `<p class="debug-note">DEBUG SWITCH ON · THE PROOF ISN'T CHECKED</p>`;
  } else {
    proof = `<p style="margin:0">Show it: a screenshot of the mod page's permissions with changes by AI allowed (on Nexus, <b>AI Modification &amp; Training permission</b> ticked), or a message from the author. The AI helper checks it before it starts.</p>
      <div class="fix-file"><button type="button" class="btn btn-ghost btn-small" data-act="fix-proof">CHOOSE A SCREENSHOT…</button>${f.proofPath
        ? `<span>${esc(fileName(f.proofPath))}</span><button type="button" class="linkish" data-act="fix-proof-clear">REMOVE</button>` : ''}</div>
      <div class="field"><label for="fix-text">OR PASTE THE AUTHOR'S MESSAGE</label><textarea id="fix-text" data-fix="proofText" rows="3" placeholder="Their message, with their name">${esc(f.proofText)}</textarea></div>`;
  }
  const sent = local
    ? `It runs on this PC: nothing leaves it.${f.proofPath && !checked ? ' To read a screenshot, your local model must be able to look at pictures (for example gemma3:4b).' : ''}`
    : `This sends the mod's readme, install.xml and file names${checked ? '' : ', and your proof,'} to Anthropic, and your account pays: usually a few cents.`;
  const v = f.verdict;
  const verdict = v && !v.accepted
    ? `<div class="verdict" role="alert"><b>PERMISSION NOT ACCEPTED</b><span>${esc(v.reason)}</span>
        <span class="hint">Checked by ${esc(v.by)}: it saw ${esc(KIND[v.kind] || KIND.other)}, which ${esc(PERM[v.aiPermission] || PERM.not_shown)}${v.namesSeen ? `, naming ${esc(v.namesSeen)}` : ''}.</span></div>`
    : '';
  return box(`<p style="margin:0">Let ${esc(who)} look at the mod and fix what stops the stash reading it. It can only rename and leave out the mod's model and texture files, in a copy: your download stays as it is, and you see every change before you add the gun.</p>
    <label class="check"><input type="checkbox" data-fix="confirmed" ${f.confirmed ? 'checked' : ''}><span>I have permission from the mod's author to edit this mod with AI.</span></label>
    ${proof}
    ${verdict}
    ${f.error ? `<p class="hint" style="margin:0" role="alert">${esc(f.error)}</p>` : ''}
    <div><button type="button" class="btn btn-red btn-small" id="fix-go" data-act="ai-fix" ${fixReady() ? '' : 'disabled'}>LET THE AI FIX IT</button></div>
    <span class="hint">${esc(sent)} The AI can be wrong, so check the gun in game.</span>`);
}

// what the AI changed in the copy this review shows
function editionBox(p) {
  const e = p.edition;
  return `<section class="box ai-box"><h3>AI EDITION</h3>
    <p style="margin:0">${esc(e.diagnosis)}</p>
    ${e.changes.length ? `<ul class="notes changes">${e.changes.slice(0, 6).map((c) => `<li>${esc(c)}</li>`).join('')}${e.changes.length > 6 ? `<li>and ${e.changes.length - 6} more like these</li>` : ''}</ul>` : ''}
    ${e.note ? `<p style="margin:0"><span class="muted">Note:</span> ${esc(e.note)}</p>` : ''}
    ${p.verdict?.reason ? `<p style="margin:0"><span class="muted">Permission:</span> ${esc(p.verdict.reason)}</p>` : ''}
    <span class="hint">Changed by ${esc(e.by)} in a copy of the mod; your download is as it was. ${esc(e.permission)} Check the changes before you add the gun: the AI can be wrong.</span>
  </section>`;
}

// the stash couldn't use the mod: why, other versions to try, and the AI fix
function viewFailed(p, head) {
  const opts = p.variants
    .map((v) => `<label class="choice${S.variant === v ? ' on' : ''}"><input type="radio" name="variant" value="${esc(v)}" ${S.variant === v ? 'checked' : ''}><span><b>${esc(v)}</b></span></label>`)
    .join('');
  const versions = p.variants.length
    ? `<fieldset class="settings" style="border:0;padding:0;margin:0"><legend class="kicker" style="color:#4A4136;margin-bottom:12px">TRY ANOTHER VERSION IN THE ARCHIVE</legend>${opts}
        <div style="margin-top:12px"><button type="button" class="btn btn-ghost btn-small" data-act="pick-variant" ${S.variant ? '' : 'disabled'}>TRY THIS VERSION</button></div></fieldset>`
    : '';
  return `${head(`${esc(p.source)}${p.author ? ` by ${esc(p.author)}` : ''}: the stash can't use this mod as it is.`)}
  <div class="sheet"><div class="paper narrow"><div class="failed">
    <section class="box ink"><h3>WHAT THE STASH FOUND</h3><p style="margin:0">${esc(p.error)}</p></section>
    ${versions}
    ${p.canFix ? aiFixBox(p) : ''}
  </div></div></div>
  <div class="bottom-bar"><button type="button" class="btn btn-ghost" data-act="cancel-review">CANCEL</button></div>`;
}

function aiLocalSettings(s) {
  const m = S.ai.models;
  const cur = s.ollamaModel;
  const control = m && m.length
    ? `<select id="ollama" data-setting="ollamaModel"><option value="" ${cur ? '' : 'selected'}>Pick a model</option>${m
        .map((n) => `<option value="${esc(n)}" ${n === cur ? 'selected' : ''}>${esc(n)}</option>`)
        .join('')}${cur && !m.includes(cur) ? `<option value="${esc(cur)}" selected>${esc(cur)} (not in Ollama)</option>` : ''}</select>`
    : `<input id="ollama" data-setting="ollamaModel" value="${esc(cur)}" placeholder="for example qwen3:4b">`;
  const hint = m === null
    ? 'Looking for Ollama…'
    : S.ai.modelsError || (m.length
      ? 'Runs on your graphics card with Ollama. Nothing leaves this PC. Very small models (3B) can misread readmes; qwen3:4b or larger reads them well.'
      : 'Ollama is running but has no models yet. Get one with: ollama pull qwen3:4b');
  return `<div class="field"><label for="ollama">LOCAL MODEL (OLLAMA)</label>${control}<span class="hint">${esc(hint)}</span></div>`;
}

function aiOnlineSettings(st) {
  const k = st.aiKey;
  const field = k
    ? `<div class="row" style="gap:12px"><input id="ai-key" readonly value="${esc(k)}" style="flex:999 1 260px">
        <button type="button" class="btn btn-ghost" data-act="ai-key-check">CHECK IT</button><button type="button" class="btn btn-ghost" data-act="ai-key-forget">REMOVE</button></div>`
    : `<div class="row" style="gap:12px"><input id="ai-key" type="password" autocomplete="off" spellcheck="false" placeholder="sk-ant-…" style="flex:999 1 260px">
        <button type="button" class="btn btn-ghost" data-act="ai-key-save">SAVE</button></div>`;
  const hint = S.ai.keyNote || 'Make one in the Claude Console: platform.claude.com/settings/keys. It stays in your stash folder and is only ever sent to Anthropic.';
  return `<p class="hint" style="margin:0">Uses ${esc(st.aiOnlineModel)} by Anthropic with your own API key, so your Anthropic account pays: usually a cent or two per mod. Only the readme, install.xml and file names are sent, never game files.</p>
    <div class="field"><label for="ai-key">ANTHROPIC API KEY</label>${field}<span class="hint" role="status">${esc(hint)}</span></div>`;
}

// a fixed title as drawn artwork (headings.js), with the words kept as text for screen readers
// and search; plain text if the artwork is missing
function art(text) {
  const h = typeof HEADINGS === 'object' && HEADINGS[text];
  if (!h) return esc(text);
  const B = HEADING_BOX;
  const em = (n) => (n / B.upem).toFixed(3) + 'em';
  return `<span class="art"><span class="sr">${esc(text)}</span><svg aria-hidden="true" focusable="false" viewBox="${h.x} ${B.top} ${h.w} ${B.height}" width="${em(h.w)}" height="${em(B.height)}" style="vertical-align:-${em(B.below)}"><path fill="currentColor" d="${h.d}"/></svg></span>`;
}

const engraving = (g, ink, label) => (g.hand ? HAND_GUN(ink, label) : LONG_GUN(ink, label));
// the game's own wheel icon when the app has it, the drawing otherwise
const picture = (g, src, ink, label, cls = '') =>
  src ? `<img class="gun-icon ${cls}" src="${src}" alt="${esc(label || '')}">` : engraving(g, ink, label);

// ------------------------------------------------------------------ plumbing

function toast(text) {
  const t = $('#toast');
  t.textContent = text;
  t.hidden = false;
  clearTimeout(toast.timer);
  toast.timer = setTimeout(() => (t.hidden = true), 8000);
}

async function call(cmd, args) {
  try {
    return await invoke(cmd, args);
  } catch (e) {
    toast(String(e));
    throw e;
  }
}

async function refresh() {
  try {
    S.state = await invoke('get_state');
  } catch (e) {
    toast(String(e));
  }
  render();
}

function go(view) {
  S.view = view;
  S.editing = null;
  render();
  if (view === 'settings' && S.state?.settings.aiMode === 'local') loadAiModels();
  $('#view').focus({ preventScroll: true });
  window.scrollTo(0, 0);
}

// ------------------------------------------------------------------ header

function renderHeader() {
  for (const b of document.querySelectorAll('.nav')) {
    const here = b.dataset.view === (S.view === 'settings' || S.view === 'faq' ? S.view : 'stash');
    if (here) b.setAttribute('aria-current', 'page');
    else b.removeAttribute('aria-current');
  }
  const st = $('#status');
  const g = S.state?.game;
  if (!g) return (st.innerHTML = '');
  if (!g.found) {
    st.className = 'status bad';
    st.textContent = 'GAME FOLDER NOT SET';
    return;
  }
  const bits = ['RDR2 FOUND', g.lml ? 'LML' : 'NO LML'];
  if (g.scripthook) bits.push('SCRIPTHOOK');
  st.className = g.lml ? 'status' : 'status bad';
  st.innerHTML = `${g.lml ? CHECK('#C9A86A') : ''}<span>${esc(bits.join(' · '))}</span>`;
}

// ------------------------------------------------------------------ the stash

function banner(kind, text, action = '') {
  return `<div class="banner ${kind}"><span>${text}</span>${action}</div>`;
}

function viewStash() {
  const st = S.state;
  const guns = st.guns;
  const b = [];
  if (!st.game.found) b.push(banner('warn', "Couldn't find Red Dead Redemption 2 on this PC.", `<button type="button" class="btn btn-ghost btn-small" data-act="settings">SET THE GAME FOLDER</button>`));
  else if (!st.game.lml) b.push(banner('warn', "Lenny's Mod Loader isn't installed in your game folder. The stash installs through it, so add it first."));
  if (st.needGameFiles && st.game.found && st.game.lml)
    b.push(banner('warn', "The app reads the weapon files straight from your game, so you don't need other mods for them. It needs the game's keys first: a one-time step that takes about a minute.", `<button type="button" class="btn btn-red btn-small" data-act="keys">READ THE GAME'S FILES</button>`));
  for (const p of st.problems) b.push(banner('warn', esc(p)));
  if (st.oldBuilds.length) b.push(banner('', `Your test build (${esc(st.oldBuilds.join(', '))}) is still switched on. It adds the same guns, so installing switches it off.`));
  if (st.rebuildReason && guns.length) b.push(banner('', `${esc(st.rebuildReason)} Install to bring the game up to date.`, `<button type="button" class="btn btn-red btn-small" data-act="install">INSTALL NOW</button>`));
  return `
  <section class="hero"><h1>${art('The Stash')}</h1><p>Drop a weapon mod and it becomes a gun of its own. The gun it replaced stays in the game.</p></section>
  <div class="sheet">
    ${b.length ? `<div class="banners">${b.join('')}</div>` : ''}
    <div class="paper"><div class="stash">
      ${dropCard()}
      <section class="guns" aria-labelledby="guns-h">
        <div class="guns-head"><h2 id="guns-h">${art('Your guns')}</h2><span class="count">${guns.length} WEAPON${guns.length === 1 ? '' : 'S'}</span></div>
        ${guns.map(gunCard).join('')}
        <div class="empty">${guns.length ? 'Room for more…' : 'Nothing here yet. Drop a mod on the left to start.'}</div>
      </section>
    </div></div>
  </div>
  ${stashStrip()}`;
}

// the game's chest icon, or the drawn crate before the app has read the game's files
const chest = () => (S.state?.art?.chest ? `<img class="chest" src="${S.state.art.chest}" alt="" width="96" height="96">` : CRATE);

function dropCard() {
  if (S.importing) {
    return `<section class="drop" aria-live="polite">${chest()}<div class="busy"><span class="spinner"></span>OPENING THE PARCEL…</div></section>`;
  }
  const ready = S.state.game.found && S.state.game.lml && !S.state.needGameFiles;
  return `<section class="drop${S.dragging ? ' over' : ''}" id="drop" aria-labelledby="drop-h">
    ${chest()}
    <h2 id="drop-h">${art('Drop a weapon mod here')}</h2>
    <p>A .zip, .7z or .rar from Nexus, or a folder you unpacked.</p>
    <button type="button" class="btn btn-ghost" data-act="choose" ${ready ? '' : 'disabled'}>CHOOSE A FILE…</button>
    <div class="or">OR</div>
    <button type="button" class="linkish" data-act="choose-folder" ${ready ? '' : 'disabled'}>CHOOSE AN UNPACKED FOLDER</button>
  </section>`;
}

function gunCard(g) {
  const editing = S.editing === g.token;
  const [badge, cls] = !g.enabled ? ['SWITCHED OFF', ''] : g.installed ? ['INSTALLED', ''] : ['NOT INSTALLED YET', 'red'];
  const m = g.stats?.magazine;
  const bm = g.baseStats?.magazine;
  const mag = m == null ? '' : `${fmt(m)} rounds${bm != null && bm !== m ? ` <span class="muted">(the ${esc(g.baseName)} holds ${fmt(bm)})</span>` : ''}`;
  const facts = `
      <dl class="facts">
        <dt>BASED ON</dt><dd>${esc(g.baseName)} <span class="muted">(left untouched)</span></dd>
        ${mag ? `<dt>MAGAZINE</dt><dd>${mag}</dd>` : ''}
        <dt>PARTS</dt><dd>${esc(g.parts)}</dd>
        <dt>FROM</dt><dd>${esc(g.source)}</dd>
        ${g.aiEdition ? `<dt>AI EDITION</dt><dd>${esc(g.aiEdition.diagnosis || 'Fixed by the AI helper')} <span class="muted">(${esc(g.aiEdition.by)}, ${esc(g.aiEdition.date)})</span></dd>` : ''}
        <dt>HANDLING</dt><dd>${isTuned(g.tune) ? `Tuned: ${esc(tuneText(g.tune))}` : `As the mod made it`}</dd>
        <dt>IN THE FILES</dt><dd>${esc(g.baseWeapon.replace(g.baseToken.toUpperCase(), g.token.toUpperCase()))}</dd>
      </dl>
      <div class="card-actions">
        <label class="toggle"><input type="checkbox" data-act="toggle" data-token="${esc(g.token)}" ${g.enabled ? 'checked' : ''}> ENABLED</label>
        <button type="button" class="linkish" data-act="edit" data-token="${esc(g.token)}">EDIT</button>
        <button type="button" class="linkish" data-act="remove" data-token="${esc(g.token)}">REMOVE</button>
      </div>`;
  const form = `
      <div class="edit-grid">
        <div class="field"><label for="e-name">WEAPON NAME</label><input id="e-name" value="${esc(g.name)}"></div>
        <div class="field"><label for="e-label">NAME IN THE WEAPON WHEEL</label><input id="e-label" value="${esc(g.label)}"></div>
        <div class="field"><label for="e-desc">NOTES</label><textarea id="e-desc" rows="2">${esc(g.description)}</textarea></div>
        <div class="field"><span class="label">HOW IT HANDLES</span></div>
        ${tuneFields(g.tune || DEFAULT_TUNE, g, 'e', false)}
        <div class="card-actions"><button type="button" class="btn btn-red btn-small" data-act="save-edit" data-token="${esc(g.token)}">SAVE</button><button type="button" class="linkish" data-act="cancel-edit">CANCEL</button></div>
      </div>`;
  return `<article class="card${g.enabled ? '' : ' off'}" aria-label="${esc(g.name || g.label)}">
    <div class="engraving">${picture(g, g.icon, undefined, `The ${g.label} in the weapon wheel`)}</div>
    <div class="card-body">
      <div class="card-title"><h3>${esc(g.name || g.label)}</h3><span class="badge ${cls}">${badge}</span>${g.aiEdition ? '<span class="badge ai">AI EDITION</span>' : ''}</div>
      <p class="muted italic" style="margin:0">In game as “${esc(g.label)}”</p>
      ${editing ? form : facts}
    </div>
  </article>`;
}

function stashStrip() {
  const st = S.state;
  if (!st.sources.length) return '';
  const merged = st.sources.map((s) => `${esc(s.what)} (<b>${esc(s.from)}</b>)`).join(' · ');
  const can = st.game.found && st.game.lml && (st.guns.length > 0 || st.rebuildReason);
  return `<div class="strip"><span>MERGED INTO ${merged} — nothing removed from other mods</span>
    <div class="actions"><button type="button" class="btn btn-ghost btn-small" data-act="install" ${can ? '' : 'disabled'}>${st.rebuildReason ? 'INSTALL CHANGES' : 'REBUILD MERGES'}</button></div></div>`;
}

// ------------------------------------------------------------------ review the parcel

function statRow(name, mod, base, unit = '') {
  if (mod == null) return '';
  const same = base != null && Math.abs(mod - base) < 1e-6;
  const cmp = base == null ? '' : same ? 'same' : `${fmt(base)}${unit}`;
  return `<dt>${name}</dt><dd>${fmt(mod)}${unit}${cmp ? ` <span class="muted">(${cmp})</span>` : ''}</dd>`;
}

function viewReview() {
  const p = S.parcel;
  const head = (sub) => `<section class="hero"><span class="kicker">STEP 1 OF 2</span><h1>${art('Parcel Received')}</h1><p>${sub}</p></section>`;
  if (p.error) return viewFailed(p, head);
  if (!p.guns.length) {
    const opts = p.variants
      .map((v, i) => `<label class="choice${S.variant === v ? ' on' : ''}"><input type="radio" name="variant" value="${esc(v)}" ${S.variant === v ? 'checked' : ''}><span><b>${esc(v)}</b></span></label>`)
      .join('');
    return `${head(`${esc(p.source)} holds more than one version of the same gun. Pick the one you want.`)}
    <div class="sheet"><div class="paper narrow"><fieldset class="settings" style="border:0;padding:0;margin:0"><legend class="kicker" style="color:#4A4136;margin-bottom:12px">VERSIONS IN THE ARCHIVE</legend>${opts}</fieldset>${aiBox('variant')}</div></div>
    <div class="bottom-bar"><button type="button" class="btn btn-ghost" data-act="cancel-review">CANCEL</button><button type="button" class="btn btn-red" data-act="pick-variant" ${S.variant ? '' : 'disabled'}>CONTINUE</button></div>`;
  }
  const g = p.guns[S.gunIndex];
  const many = p.guns.length > 1
    ? `<section class="field"><span class="label">THIS MOD CHANGES ${p.guns.length} GUNS. ADD WHICH ONE?</span>${p.guns
        .map((x, i) => `<label class="choice${i === S.gunIndex ? ' on' : ''}"><input type="radio" name="gun-pick" value="${i}" ${i === S.gunIndex ? 'checked' : ''}><span><b>${esc(x.baseName.toUpperCase())}</b>${esc(x.parts)}</span></label>`)
        .join('')}</section>`
    : '';
  const s = g.stats || {};
  const bs = g.baseStats || {};
  const ytd = g.models.some((m) => m.toLowerCase().endsWith('.ytd'));
  return `${head(`${esc(p.source)}${p.author ? ` by ${esc(p.author)}` : ''} — ${plural(p.fileCount, 'file')}`)}
  <div class="sheet"><div class="paper"><div class="review">
    <div class="review-main">
      <section style="display:flex;flex-direction:column;gap:16px">
        <h2>${art('What this mod does')}</h2>
        <div class="swap">
          <figure>${picture(g, g.baseIcon, '#5A4F40', `The ${g.baseName}`, 'old')}<figcaption><span>IT REPLACES</span>${esc(g.baseName)}</figcaption></figure>
          ${ARROW}
          <figure class="new">${picture(g, g.icon || g.baseIcon, '#1E1A15', 'The new gun')}<figcaption><span>YOU GET A NEW GUN</span><span id="new-caption" style="font-family:var(--serif);font-size:17px;letter-spacing:0;color:var(--ink)">${esc(S.form.label || 'Your new gun')} — the ${esc(g.baseName)} stays as it is</span></figcaption></figure>
        </div>
      </section>
      ${many}
      <section style="display:flex;flex-direction:column;gap:18px">
        <h2>${art('Name it')}</h2>
        <div class="row">
          <div class="field"><label for="f-name">WEAPON NAME</label><input id="f-name" data-field="name" value="${esc(S.form.name)}" placeholder="Thompson M1921"></div>
          <div class="field"><label for="f-label">NAME IN THE WEAPON WHEEL</label><input id="f-label" data-field="label" value="${esc(S.form.label)}" placeholder="Tommy Gun"></div>
        </div>
        <div class="field"><label for="f-desc">NOTES</label><textarea id="f-desc" data-field="description" rows="2" placeholder="Anything you want to remember about it">${esc(S.form.description)}</textarea>
          <span class="hint">The wheel name is what the game shows. It also names the files, so pick one you like.</span></div>
      </section>
      <section style="display:flex;flex-direction:column;gap:14px">
        <h2>${art('How it handles')}</h2>
        <label class="choice ${S.tuning ? '' : 'on'}"><input type="radio" name="handling" value="faithful" ${S.tuning ? '' : 'checked'}><span><b>FAITHFUL TO THE MOD — RECOMMENDED</b>Exactly as the author made it: it fires and reloads like the ${esc(g.baseName)} it replaced, and the model is always complete.</span></label>
        <label class="choice ${S.tuning ? 'on' : ''}"><input type="radio" name="handling" value="tune" ${S.tuning ? 'checked' : ''}><span><b>TUNE IT</b>Faster fire, faster reloads, or another gun's animations. You can change it later with EDIT on the gun's card.</span></label>
        ${S.tuning ? tuneFields(S.form.tune, g, 'f', true) : ''}
      </section>
    </div>
    <aside class="review-side">
      ${p.edition ? editionBox(p) : ''}
      ${aiBox('names')}
      <section class="box"><h3>FOUND IN THE PARCEL</h3><ul class="ticks">
        <li>${CHECK()}<span>Gun model <span class="muted">(${esc(g.mainModel)})</span></span></li>
        <li>${CHECK()}<span>${esc(g.parts)}</span></li>
        <li class="${g.hasStats ? '' : 'no'}">${g.hasStats ? CHECK() : DASH}<span>${g.hasStats ? 'Its own stats' : "No stats file: starts with the original's stats"}</span></li>
        <li class="${g.icon ? '' : 'no'}">${g.icon ? CHECK() : DASH}<span>${g.icon ? 'Its own weapon wheel icon' : "No wheel icon: shows the original's"}</span></li>
        ${ytd ? '' : `<li class="no">${DASH}<span>No textures of its own</span></li>`}
        ${S.tuning && S.form.tune.animations
          ? `<li>${CHECK()}<span>The ${esc(gunName(S.form.tune.animations))}'s animations <span class="muted">(TUNE IT)</span></span></li>`
          : `<li class="no">${DASH}<span>No animations: uses the ${esc(g.baseName)}'s</span></li>`}
      </ul></section>
      ${g.hasStats ? `<section class="box"><h3>STATS FROM THE MOD</h3><dl class="stats">
        ${statRow('Magazine', s.magazine, bs.magazine)}${statRow('Damage', s.damage, bs.damage)}${statRow('Time between shots', s.timeBetweenShots, bs.timeBetweenShots, ' s')}
      </dl><span class="hint">In brackets: the ${esc(g.baseName)} in your game now.</span></section>` : ''}
      <section class="box ink"><h3>HOW IT WAS MATCHED</h3>
        <p style="margin:0">The game's catalogue lists <b>${esc(g.mainModel)}</b> as the ${esc(g.baseName)}'s model, so this mod replaces that gun.</p>
        ${g.notes.length ? `<ul class="notes">${g.notes.map((n) => `<li>${esc(n)}</li>`).join('')}</ul>` : ''}
      </section>
    </aside>
  </div></div></div>
  <div class="bottom-bar"><button type="button" class="btn btn-ghost" data-act="cancel-review">CANCEL</button><button type="button" class="btn btn-red" data-act="add">ADD &amp; INSTALL</button></div>`;
}

// ------------------------------------------------------------------ install

function viewInstall() {
  const I = S.install;
  const rows = I.steps
    .map((s, i) => `<li><span class="num">${String(i + 1).padStart(2, '0')}</span><span class="t">${esc(s.title)}</span><span class="d">${esc(s.detail)}</span>${CHECK()}</li>`)
    .join('');
  const working = I.running ? `<li><span class="num">${String(I.steps.length + 1).padStart(2, '0')}</span><span class="t busy"><span class="spinner"></span>Working…</span></li>` : '';
  let end = '';
  if (I.result) {
    const names = Object.keys(I.result.report || {});
    end = I.result.guns
      ? `<div class="result"><div><h2>${art('Ready to ride')}</h2><p>${S.state?.settings?.sellAtGunsmiths
        ? `Your stash is in the game. Every gunsmith that sells the gun one is based on sells it too: it has its own page in the catalogue, after that gun's page. A trainer's "give weapon" works as well: <b>${esc(names.join(', '))}</b>.`
        : `Your stash is in the game. Give yourself a gun with a trainer's "give weapon": <b>${esc(names.join(', '))}</b>.`} A gun a save already has stays in that save.</p></div>
         <div class="actions"><button type="button" class="btn btn-ghost" data-act="home">BACK TO THE STASH</button><button type="button" class="btn btn-red" data-act="launch">LAUNCH THE GAME</button></div></div>`
      : `<div class="result"><div><h2>${art('Stash emptied')}</h2><p>No guns are switched on, so the add-on was taken out of the game.</p></div><div class="actions"><button type="button" class="btn btn-ghost" data-act="home">BACK TO THE STASH</button></div></div>`;
  }
  if (I.error) {
    end = `<div class="result err"><div><h2>${art("That didn't work")}</h2><p>${esc(I.error)}</p><p>Only the steps ticked above were done.</p></div><div class="actions"><button type="button" class="btn btn-ghost" data-act="home">BACK TO THE STASH</button></div></div>`;
  }
  return `<section class="hero"><span class="kicker">STEP 2 OF 2</span><h1>${art('Into the Stash')}</h1><p>Your other mods' files are merged, never overwritten.</p></section>
  <div class="sheet"><div class="paper narrow">
    <h3 class="muted" style="margin-bottom:6px">THE LEDGER</h3>
    <ol class="ledger" aria-live="polite">${rows}${working}</ol>
    ${end}
  </div></div>`;
}

// ------------------------------------------------------------------ the game's keys

function viewKeys() {
  const K = S.keys;
  const k = S.state.keys;
  const waiting = K.phase === 'waiting';
  const done = K.phase === 'done';
  const step = (n, state, title, body) =>
    `<li class="kstep ${state}"><span class="num">${n}</span><div><span class="t">${title}</span><div class="d">${body}</div></div>${state === 'done' ? CHECK() : ''}</li>`;
  const s1 = K.phase === 'idle' ? 'now' : 'done';
  const s2 = done ? 'done' : waiting ? 'now' : '';
  const prep = K.phase === 'preparing'
    ? `<div class="busy"><span class="spinner"></span>GETTING READY…</div>`
    : K.phase === 'idle'
      ? `<button type="button" class="btn btn-red btn-small" data-act="keys-start">GET READY</button>`
      : '';
  const wait = waiting
    ? `<div class="busy"><span class="spinner"></span>WAITING FOR THE GAME${K.found ? ` · ${K.found} OF 166 KEYS SO FAR` : ''}…</div>
       ${k.lastLog ? `<p class="hint">Reader: ${esc(k.lastLog.replace(/^\S+ \S+ /, ''))}</p>` : ''}
       <div class="card-actions"><button type="button" class="btn btn-ghost btn-small" data-act="launch" ${S.state.game.running ? 'disabled' : ''}>START THE GAME</button></div>`
    : '';
  const end = done
    ? `<div class="result"><div><h2>${art('Done')}</h2><p>The app reads the game's own files now. You can close the game; the reader leaves your game folder once it's closed.</p></div>
       <div class="actions"><button type="button" class="btn btn-red" data-act="home">BACK TO THE STASH</button></div></div>`
    : K.error
      ? `<div class="result err"><div><h2>${art("That didn't work")}</h2><p>${esc(K.error)}</p></div><div class="actions"><button type="button" class="btn btn-ghost" data-act="keys-start">TRY AGAIN</button></div></div>`
      : '';
  return `<section class="hero"><span class="kicker">ONE TIME</span><h1>${art("Read the Game's Files")}</h1>
    <p>The game keeps its files in locked archives, and the keys exist only while it runs.</p></section>
  <div class="sheet"><div class="paper narrow">
    <ol class="ledger keys" aria-live="polite">
      ${step('01', s1, 'Get ready', `<p>The app puts a small reader, <code>JohnsWeaponStash.asi</code>, in your game folder. It only looks for the keys and writes them to a file next to it. Nothing is sent anywhere.</p>${prep}`)}
      ${step('02', s2, 'Start the game', `<p>Start Red Dead Redemption 2 and wait for the main menu, about a minute. Lenny's Mod Loader's ASI loader starts the reader with the game. The app notices by itself when it's done.</p>${wait}`)}
      ${step('03', done ? 'done' : '', 'Keep the keys', `<p>The app checks the keys against the game's files and keeps them in its own folder, then takes the reader out of your game folder.</p>`)}
    </ol>
    ${end}
    ${done ? '' : `<div class="card-actions" style="margin-top:18px"><button type="button" class="linkish" data-act="keys-cancel">${waiting ? 'STOP WAITING' : 'BACK'}</button></div>`}
  </div></div>`;
}

async function keysStart() {
  S.keys = { phase: 'preparing', found: 0, error: '' };
  render();
  try {
    await invoke('keys_start');
    S.keys.phase = 'waiting';
    keysPoll();
  } catch (e) {
    S.keys = { phase: 'idle', found: 0, error: String(e) };
  }
  await refresh();
}

function keysPoll() {
  clearTimeout(keysPoll.timer);
  if (S.keys.phase !== 'waiting') return;
  keysPoll.timer = setTimeout(async () => {
    try {
      const p = await invoke('keys_check');
      S.keys.found = p.keys;
      if (p.done) {
        S.keys.phase = 'done';
        await refresh();
        return;
      }
    } catch (e) {
      S.keys = { phase: 'idle', found: 0, error: String(e) };
    }
    if (S.view === 'keys') await refresh();
    keysPoll();
  }, 3000);
}

function openKeys() {
  const k = S.state.keys;
  if (S.keys.phase !== 'waiting' && S.keys.phase !== 'preparing') {
    S.keys = { phase: k.waiting ? 'waiting' : 'idle', found: 0, error: '' };
    if (k.waiting) keysPoll();
  }
  go('keys');
}

// ------------------------------------------------------------------ settings

function viewSettings() {
  const st = S.state;
  const s = st.settings;
  const g = st.game;
  const seg = (v, text) => `<label class="${s.aiMode === v ? 'on' : ''}"><input type="radio" name="ai" value="${v}" data-setting="aiMode" ${s.aiMode === v ? 'checked' : ''}>${text}</label>`;
  const tick = (ok, yes, no) => `<li class="${ok ? '' : 'no'}">${ok ? CHECK() : DASH}<span>${ok ? yes : no}</span></li>`;
  return `<section class="hero"><h1>${art('Settings')}</h1><p>Where the game lives, and how careful to be.</p></section>
  <div class="sheet"><div class="paper narrow"><div class="settings">
    <section>
      <h2>${art('The game')}</h2>
      <div class="field"><label for="gamedir">GAME FOLDER</label>
        <div class="row" style="gap:12px"><input id="gamedir" readonly value="${esc(g.dir || '')}" placeholder="Not set" style="flex:999 1 380px">
        <button type="button" class="btn btn-ghost" data-act="game-change">CHANGE…</button><button type="button" class="btn btn-ghost" data-act="game-find">FIND IT</button></div></div>
      <ul class="ticks">
        ${tick(g.found, 'Red Dead Redemption 2 found', 'RDR2.exe not found in that folder')}
        ${tick(g.lml, "Lenny's Mod Loader found", "Lenny's Mod Loader not found: the stash needs it")}
        ${tick(g.scripthook, 'ScriptHookRDR2 found', 'ScriptHookRDR2 not found (the stash itself doesn\'t need it)')}
      </ul>
    </section>
    <section>
      <h2>${art("The game's files")}</h2>
      <p style="margin:0" class="muted">The app reads the weapon files straight from your game's archives, with keys it read from the game once. They stay on this PC.</p>
      <ul class="ticks">${tick(st.keys.haveKeys, `${st.keys.keys} of 166 archive keys read from your game`, 'Not read yet')}</ul>
      <div><button type="button" class="btn btn-ghost" data-act="keys" ${g.found ? '' : 'disabled'}>${st.keys.haveKeys ? 'READ THEM AGAIN' : "READ THE GAME'S FILES"}</button></div>
    </section>
    <section>
      <h2>${art('The AI helper')}</h2>
      <p style="margin:0" class="muted">It reads a mod's readme and file names, then suggests names for the gun and, when an archive holds several versions, which one to use. When the stash can't read a mod, it can also try to fix it, with the mod author's permission. You see what it suggests and choose whether to use it.</p>
      <fieldset class="seg" style="border:0;padding:0;margin:0"><legend class="field label" style="position:absolute;left:-9999px">AI helper</legend>
        ${seg('local', 'ON THIS PC')}${seg('hosted', 'ONLINE')}${seg('off', 'OFF')}</fieldset>
      ${s.aiMode === 'local' ? aiLocalSettings(s) : ''}
      ${s.aiMode === 'hosted' ? aiOnlineSettings(st) : ''}
    </section>
    <section>
      <h2>${art('Safety')}</h2>
      <label class="check"><input type="checkbox" data-setting="autoRebuild" ${s.autoRebuild ? 'checked' : ''}>Rebuild the merges when your other mods change (when the app opens)</label>
      <label class="check"><input type="checkbox" data-setting="backupSaves" ${s.backupSaves ? 'checked' : ''}>Back up my saves before every install</label>
      <label class="check"><input type="checkbox" data-setting="sellAtGunsmiths" ${s.sellAtGunsmiths ? 'checked' : ''}>Sell my guns at the gunsmiths (each one after the gun it's based on)</label>
    </section>
    <section>
      <h2>${art('Credits')}</h2>
      <dl class="facts">
        <dt>MADE BY</dt><dd>kserezz</dd>
        <dt>APP ICON</dt><dd>Red Dead Redemption promotional art by Roxie Vizcarra</dd>
        <dt>TITLES</dt><dd>Drawn with Chinese Rocks by Typodermic Fonts (artwork only; the font isn't included)</dd>
        <dt>FONTS</dt><dd>EB Garamond, Oswald and Playfair Display SC (SIL Open Font License)</dd>
        <dt>PICTURES</dt><dd>Gun and map icons are read from your own copy of the game</dd>
        <dt>GAME FILES</dt><dd>Reading the game's archives follows librdr3 by Dylan Ascencio (MIT), rage-cli by VIRUXE and rage-parser-dumps by alexguirre (MIT)</dd>
        <dt>RAR FILES</dt><dd>Opened with UnRAR by Alexander Roshal</dd>
        <dt>VERSION</dt><dd><span data-act="version-tap">${esc(st.version)}</span>${st.debug
          ? ` <span class="badge red">DEBUG · PROOF CHECK OFF</span> <button type="button" class="linkish" data-act="debug-lock">LOCK</button>` : ''}</dd>
        ${S.debug.ask && !st.debug ? `<dt><label for="debug-pw">PASSWORD</label></dt><dd><div class="row" style="gap:12px;align-items:center"><div class="field" style="flex:999 1 200px"><input id="debug-pw" type="password" autocomplete="off" spellcheck="false"></div>
          <button type="button" class="btn btn-ghost btn-small" data-act="debug-unlock">UNLOCK</button></div>${S.debug.note ? `<span class="hint" role="status">${esc(S.debug.note)}</span>` : ''}</dd>` : ''}
      </dl>
    </section>
  </div></div></div>`;
}

// ------------------------------------------------------------------ FAQ

function viewFaq() {
  const st = S.state;
  const names = st.guns
    .filter((g) => g.enabled)
    .map((g) => g.baseWeapon.replace(g.baseToken.toUpperCase(), g.token.toUpperCase()));
  const yours = names.length
    ? `<p>Your guns' names: ${names.map((n) => `<code>${esc(n)}</code>`).join(', ')}.</p>`
    : '<p>Each gun in your stash shows its name under IN THE FILES.</p>';
  const qa = [
    ['Does this replace my original gun?',
      `<p>No. A weapon mod becomes a gun of its own, with its own name in the game's files. The gun the mod was made for, like the Springfield, stays exactly as it was.</p>`],
    ['How do I get my new gun in the game?',
      `<p>Buy it from a gunsmith. Every gunsmith that sells the gun it's based on sells it too: open the catalogue, and it has its own page right after that gun's page, with its own price, parts and customising. You can also give it to yourself with a trainer's "give weapon" and the gun's name from the files. Once Arthur or John has it, it's kept in your save like any other gun.</p><p>Gunsmiths open up over the story, as they do for the original gun. If you'd rather not see your guns in the shops, switch it off in Settings.</p>${yours}`],
    ['What do I need?',
      `<p>Red Dead Redemption 2 in Story Mode, and Lenny's Mod Loader. Nothing else: the app reads the game's own weapon files, so Red Dead Offline and WhyEm's DLC aren't needed any more (they still work alongside it).</p><p>The first time, the app asks you to start the game once, so it can read the keys the game's files are locked with. That takes about a minute.</p>`],
    ['Why do I have to start the game once?',
      `<p>The game keeps its files in locked archives, and the keys exist only while it runs. The app puts a small reader, <code>JohnsWeaponStash.asi</code>, in your game folder. While the game starts, the reader finds the keys and writes them to a file next to it. The app checks them, keeps them in its own folder and takes the reader out again.</p><p>Nothing is sent anywhere: the keys stay on your PC. After a game update the app reads the new files by itself.</p>`],
    ['Which weapon mods work?',
      `<p>Mods that swap a gun's model, with or without their own stats. Drop the .zip, .7z or .rar from Nexus as it is, or a folder you unpacked.</p><p>If an archive holds several versions of the same gun, the app asks which one you want. When the stash can't read a mod, the AI helper can try to fix it, with the author's permission (see below).</p>`],
    ['Will it break my other mods?',
      `<p>It only adds. Your new guns go into the files your other mods already change, and nothing of theirs is removed. Where no mod changes a file, the app uses the game's own copy. The stash loads last in Lenny's Mod Loader, so its merged files are the ones the game uses.</p><p>If you install or update a mod that changes the same files, the app notices and rebuilds the merges the next time it opens (you can turn that off in Settings).</p>`],
    ['Why does my new gun fire and reload like the original?',
      `<p>A weapon mod is built to fit the gun it replaces, so by default the new gun keeps that gun's animations, with the mod's own model and stats. That's the safe choice: the model is always complete.</p><p>To change it, pick TUNE IT when you add the gun, or EDIT on its card later: it can fire up to three times as fast, reload up to twice as fast, or use another gun's animations. Another gun's animations can hide parts of some models (they move parts the model doesn't have, or not the ones it has), so if it looks wrong, switch back and install again.</p>`],
    ["Which icon does my gun get in the weapon wheel?",
      `<p>Its own, when the mod comes with one: many gun mods ship a weapon wheel picture of their gun (a file called multiwheel_weapons.ytd), and the app gives it to the new gun, leaving the original gun's icon as it is. The stash shows that picture on the gun's card. A mod without one borrows the icon of the gun it was made for.</p>`],
    ['My gun fires but is invisible. What now?',
      `<p>The copy of the gun in your save is out of date. That happens when you change a gun after Arthur or John already has it, for example by installing another version of the mod under the same name.</p><p>Remove the gun with your trainer, then give it again: the new copy shows the model.</p>`],
    ['Is my save safe?',
      `<p>Before every install the app copies your saves into its backups folder. You can turn that off in Settings.</p><p>Keep a gun installed while a save has it: what the game does with a gun that's gone hasn't been tested yet.</p>`],
    ['How do I undo it?',
      `<p>Untick a gun or remove it, then install: the add-on is rebuilt without it, or taken out of the game when no guns are left.</p><p>The app also keeps your Lenny's Mod Loader list as it was before its first install, as <code>lml/mods.xml.jws-before-first-install</code> in your game folder.</p>`],
    ['Can I use this in Red Dead Online?',
      `<p>No. These mods are for Story Mode only. Don't take a modded game online.</p>`],
    ['Where are my files?',
      `<p>Your stash (the guns you added, save backups, the game's keys and the copies of its weapon files): <code>${esc(st.stashDir)}</code></p><p>In the game folder: <code>lml/JohnsWeaponStash</code>, plus its line in <code>lml/mods.xml</code>.</p>`],
    ['What does the AI helper do?',
      `<p>It reads a mod's readme and file names, then suggests names for the gun and, when an archive holds several versions, which one to use. It only suggests: you see what it says, and nothing is used until you pick it. When the stash can't read a mod, it can also try to fix it (next question).</p><p>It's off until you turn it on in Settings. It can run on this PC with Ollama (nothing leaves your PC), or online with Claude by Anthropic using your own API key: your Anthropic account pays, usually a cent or two per mod, and only the readme, install.xml and file names are sent, never game files.</p><p>Finding which gun a mod replaces doesn't use AI: the app reads the model names, which is exact.</p>`],
    ["What does the AI fix do, and why does it want proof?",
      `<p>Some mods name their files in ways the stash doesn't recognise, or pack two guns in one archive. When the stash can't read a mod, the AI helper can look at it and rename or leave out its model and texture files until the stash can. It works on a copy, so your download stays as it is, and it never changes what's inside a file. You see every change before you add the gun, and the gun's card says it's an AI edition.</p><p>Changing someone's mod with AI needs their permission, so you tick that you have it, and show it: a screenshot of the mod page's permissions with changes by AI allowed (on Nexus, the AI Modification &amp; Training permission), or a message from the author. The AI helper checks it before it starts, and the app keeps it in your stash folder, under proofs.</p><p>Online, the proof and the mod's readme, install.xml and file names go to Anthropic. On this PC nothing leaves it, but reading a screenshot needs a local model that can look at pictures.</p>`],
  ];
  return `<section class="hero"><span class="kicker">FAQ</span><h1>${art('Questions')}</h1><p>Straight answers about the stash and your game.</p></section>
  <div class="sheet"><div class="paper narrow faq">
    ${qa.map(([q, a]) => `<details><summary>${esc(q)}</summary><div class="answer">${a}</div></details>`).join('')}
  </div></div>`;
}

// ------------------------------------------------------------------ render and actions

function render() {
  renderHeader();
  const v = $('#view');
  if (!S.state) {
    v.innerHTML = `<section class="hero"><div class="busy"><span class="spinner"></span>LOADING…</div></section>`;
    return;
  }
  v.innerHTML =
    S.view === 'review' && S.parcel
      ? viewReview()
      : S.view === 'install'
        ? viewInstall()
        : S.view === 'settings'
          ? viewSettings()
          : S.view === 'faq'
            ? viewFaq()
            : S.view === 'keys'
              ? viewKeys()
              : viewStash();
}

async function importPath(path) {
  if (S.importing || S.install.running) return;
  if (S.parcel) invoke('discard_parcel', { id: S.parcel.id }).catch(() => {});
  S.parcel = null;
  S.importing = true;
  S.view = 'stash';
  render();
  try {
    const p = await invoke('import_mod', { path, variant: null, parcel: null });
    openParcel(p);
  } catch (e) {
    toast(String(e));
  } finally {
    S.importing = false;
    render();
  }
}

function openParcel(p) {
  S.parcel = p;
  S.gunIndex = 0;
  S.variant = '';
  S.form = { name: p.suggestedName, label: p.suggestedLabel, description: '', tune: { ...DEFAULT_TUNE } };
  S.tuning = false;
  S.ai.advice = null;
  S.ai.fix = null;
  S.view = 'review';
  window.scrollTo(0, 0);
}

async function chooseFile(directory) {
  const path = await T.dialog.open({
    multiple: false,
    directory,
    title: directory ? 'Pick an unpacked weapon mod folder' : 'Pick a weapon mod',
    filters: directory ? undefined : [{ name: 'Weapon mod (.zip, .7z, .rar)', extensions: ['zip', '7z', 'rar'] }],
  });
  if (typeof path === 'string') importPath(path);
}

async function startInstall() {
  if (S.install.running) return;
  S.install = { running: true, steps: [], result: null, error: null };
  go('install');
  try {
    S.install.result = await invoke('install');
    S.install.steps = S.install.result.steps;
  } catch (e) {
    S.install.error = String(e);
  } finally {
    S.install.running = false;
    await refresh();
  }
}

async function saveSetting(key, value) {
  await call('save_settings', { settings: { ...S.state.settings, [key]: value } }).catch(() => {});
  await refresh();
}

document.addEventListener('click', async (e) => {
  const b = e.target.closest('[data-act]');
  if (!b || b.disabled) return;
  const token = b.dataset.token;
  switch (b.dataset.act) {
    case 'choose':
      return chooseFile(false);
    case 'choose-folder':
      return chooseFile(true);
    case 'settings':
      return go('settings');
    case 'home':
      return go('stash');
    case 'install':
      return startInstall();
    case 'keys':
      return openKeys();
    case 'keys-start':
      return keysStart();
    case 'keys-cancel':
      clearTimeout(keysPoll.timer);
      if (S.keys.phase === 'waiting') await call('keys_cancel').catch(() => {});
      S.keys = { phase: 'idle', found: 0, error: '' };
      await refresh();
      return go('stash');
    case 'launch':
      return call('launch_game').then(() => toast('Starting Red Dead Redemption 2…'), () => {});
    case 'edit':
      S.editing = token;
      return render();
    case 'cancel-edit':
      S.editing = null;
      return render();
    case 'save-edit':
      try {
        await call('update_gun', { token, name: $('#e-name').value, label: $('#e-label').value, description: $('#e-desc').value, tune: readTune('e') });
        S.editing = null;
        await refresh();
      } catch (_) {}
      return;
    case 'remove': {
      const g = S.state.guns.find((x) => x.token === token);
      const ok = await T.dialog.ask(
        `Take the ${g.label} out of your stash? It leaves the game at your next install.\n\nIf a save has this gun, keep a backup of that save: what the game does with a gun that's gone hasn't been tested yet.`,
        { title: 'Remove gun', kind: 'warning', okLabel: 'Remove', cancelLabel: 'Keep it' },
      );
      if (ok) {
        await call('remove_gun', { token }).catch(() => {});
        await refresh();
      }
      return;
    }
    case 'cancel-review':
      if (S.parcel) invoke('discard_parcel', { id: S.parcel.id }).catch(() => {});
      S.parcel = null;
      return go('stash');
    case 'ai-ask':
      askAi();
      return;
    case 'ai-use-names': {
      const g = S.ai.advice?.result?.guns[S.gunIndex];
      if (!g) return;
      if (g.name) S.form.name = g.name;
      if (g.label) S.form.label = g.label;
      render();
      return;
    }
    case 'ai-use-variant':
      S.variant = S.ai.advice?.result?.variant || S.variant;
      render();
      return;
    case 'ai-key-save':
      try {
        await call('save_ai_key', { key: $('#ai-key').value });
        S.ai.keyNote = 'Saved. CHECK IT asks Anthropic whether the key works (free).';
        await refresh();
      } catch (_) {}
      return;
    case 'ai-key-forget':
      await call('forget_ai_key').catch(() => {});
      S.ai.keyNote = 'Removed from this PC. To stop the key working anywhere, delete it in the Claude Console too.';
      await refresh();
      return;
    case 'ai-key-check':
      S.ai.keyNote = 'Asking Anthropic…';
      render();
      try {
        S.ai.keyNote = await invoke('check_ai_key');
      } catch (e) {
        S.ai.keyNote = String(e);
      }
      render();
      return;
    case 'ai-fix':
      aiFix();
      return;
    case 'fix-proof': {
      const path = await T.dialog.open({
        multiple: false,
        directory: false,
        title: "Pick a screenshot of the author's permission",
        filters: [{ name: 'Picture (.png, .jpg, .webp, .gif)', extensions: ['png', 'jpg', 'jpeg', 'webp', 'gif'] }],
      });
      if (typeof path === 'string') {
        fixState().proofPath = path;
        render();
      }
      return;
    }
    case 'fix-proof-clear':
      fixState().proofPath = '';
      render();
      return;
    case 'version-tap': {
      // seven quick taps on the version number open the developer's debug switch
      const now = Date.now();
      S.debug.taps = [...S.debug.taps.filter((t) => now - t < 4000), now];
      if (S.debug.taps.length >= 7 && !S.state.debug) {
        S.debug = { taps: [], ask: true, note: '' };
        render();
        $('#debug-pw')?.focus();
      }
      return;
    }
    case 'debug-unlock': {
      const password = $('#debug-pw')?.value || '';
      if (!password) return;
      try {
        await invoke('debug_unlock', { password });
        S.debug = { taps: [], ask: false, note: '' };
        await refresh();
      } catch (err) {
        S.debug.note = String(err);
        render();
        $('#debug-pw')?.focus();
      }
      return;
    }
    case 'debug-lock':
      await call('debug_lock').catch(() => {});
      return refresh();
    case 'pick-variant': {
      const p = S.parcel;
      try {
        const np = await call('import_mod', { path: '', variant: S.variant, parcel: p.id });
        openParcel(np);
        render();
      } catch (_) {}
      return;
    }
    case 'add': {
      const p = S.parcel;
      b.disabled = true;
      try {
        await call('add_gun', { parcel: p.id, index: S.gunIndex, name: S.form.name, label: S.form.label, description: S.form.description, tune: S.tuning ? S.form.tune : null });
        S.parcel = null;
        await startInstall();
      } catch (_) {
        b.disabled = false;
      }
      return;
    }
    case 'game-change': {
      const dir = await T.dialog.open({ directory: true, title: 'Pick the Red Dead Redemption 2 folder' });
      if (typeof dir === 'string') {
        await call('set_game_dir', { path: dir }).catch(() => {});
        await refresh();
      }
      return;
    }
    case 'game-find': {
      const found = await invoke('find_game_dir');
      if (!found) toast("Couldn't find it in the usual places. Use CHANGE… to pick the folder.");
      return refresh();
    }
  }
});

document.addEventListener('change', async (e) => {
  const t = e.target;
  if (t.dataset.fix === 'confirmed') {
    fixState().confirmed = t.checked;
    return render();
  }
  if (t.dataset.act === 'toggle') {
    await call('set_enabled', { token: t.dataset.token, enabled: t.checked }).catch(() => {});
    return refresh();
  }
  if (t.name === 'gun-pick') {
    S.gunIndex = Number(t.value);
    S.form.tune = { ...DEFAULT_TUNE }; // another gun: its own choices
    return render();
  }
  if (t.name === 'handling') {
    S.tuning = t.value === 'tune';
    return render();
  }
  if (t.dataset.tune) {
    const k = t.dataset.tune;
    S.form.tune[k] = k === 'animations' ? t.value || null : Number(t.value);
    return;
  }
  if (t.name === 'variant') {
    S.variant = t.value;
    return render();
  }
  if (t.dataset.setting) {
    const v = t.type === 'checkbox' ? t.checked : t.value;
    await saveSetting(t.dataset.setting, v);
    if (t.dataset.setting === 'aiMode') {
      S.ai.keyNote = '';
      if (v === 'local') loadAiModels();
    }
    return;
  }
});

document.addEventListener('input', (e) => {
  const t = e.target;
  if (t.dataset.fix === 'proofText') {
    fixState().proofText = t.value;
    const go = $('#fix-go');
    if (go) go.disabled = !fixReady();
    return;
  }
  if (!t.dataset.field) return;
  S.form[t.dataset.field] = t.value;
  if (t.dataset.field === 'label') {
    const g = S.parcel.guns[S.gunIndex];
    $('#new-caption').textContent = `${t.value || 'Your new gun'} — the ${g.baseName} stays as it is`;
  }
});

for (const b of document.querySelectorAll('.nav')) b.addEventListener('click', () => go(b.dataset.view));

T.event.listen('install-step', (e) => {
  if (!S.install.running) return;
  S.install.steps.push(e.payload);
  if (S.view === 'install') render();
});

T.event.listen('ai-fix-step', (e) => {
  const f = S.ai.fix;
  if (!f?.busy || f.parcel !== e.payload.parcel || S.parcel?.id !== f.parcel) return;
  f.step = e.payload.text;
  if (e.payload.permitted) S.parcel.hasPermission = true;
  if (S.view === 'review') render();
});

document.addEventListener('keydown', (e) => {
  if (e.key === 'Enter' && e.target.id === 'debug-pw') $('[data-act="debug-unlock"]')?.click();
});

T.webview.getCurrentWebview().onDragDropEvent((ev) => {
  const p = ev.payload;
  const set = (on) => {
    S.dragging = on;
    $('#drop')?.classList.toggle('over', on);
  };
  if (p.type === 'enter' || p.type === 'over') set(true);
  else if (p.type === 'leave') set(false);
  else if (p.type === 'drop') {
    set(false);
    if (p.paths?.length) importPath(p.paths[0]);
  }
});

(async () => {
  for (const el of document.querySelectorAll('[data-art]')) el.innerHTML = art(el.textContent.trim());
  render();
  await refresh();
  const st = S.state;
  // other mods changed since the last install: rebuild if the player asked for that
  if (st?.rebuildReason?.startsWith('Another mod') && st.settings.autoRebuild && !st.game.running && st.guns.some((g) => g.enabled)) {
    startInstall();
  }
})();

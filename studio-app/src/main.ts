// Raphael Studio's page: Splat to Model's shell (ribbon, Project pane, viewport, metrics, Scene +
// Properties, status bar) with its glass panels and icons, talking to Raphael through the Rust
// backend (src-tauri): `hub` events carry every agent message, `send` sends one.
import './style.css';
import { convertFileSrc, invoke, isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { installCommands } from './commands';
import { initAppearance, openAppearance, resetWallpaper, setDefaultWallpaper } from './appearance';
import { ribbon, tabs, TABS, type Tab } from './ribbon';
import './studio.css';
import type { Shell, TabUi } from './tabs';
import { voiceTab } from './voice';
import { agentTab } from './agent';
import { visionTab } from './vision';
import { characterTab } from './character';
import { avatarsTab } from './avatars';
import { animsTab } from './anims';
import { wheelTab } from './wheel';
import { CoreCanvas } from './core';

type Json = Record<string, any>;
const $ = <T extends HTMLElement = HTMLElement>(selector: string) => document.querySelector<T>(selector)!;
const escape = (s: unknown) => String(s ?? '').replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]!));
const log = (msg: string) => { if (isTauri()) void invoke('log', { msg }); };
const t0 = performance.now();

let tab: Tab = 'home';
const live = { up: false, why: 'connecting…', last: {} as Record<string, Json> };

$('#app').innerHTML = `
<svg class="filter-defs" aria-hidden="true"><defs><filter id="refraction"><feTurbulence type="fractalNoise" baseFrequency="0.012 0.018" numOctaves="2" seed="7" result="noise"/><feDisplacementMap in="SourceGraphic" in2="noise" scale="8" xChannelSelector="R" yChannelSelector="G"/></filter></defs></svg>
<header class="glass ribbon-shell">
  <div class="tab-row"><img class="app-logo" src="/studio.png" alt="" width="20" height="20"><nav class="ribbon-tabs" role="tablist" aria-label="Ribbon">${tabs(tab)}</nav><span id="title-context">Raphael · Studio</span></div>
  <div class="ribbon" id="ribbon">${ribbon(tab)}</div>
</header>
<div class="workspace">
  <aside class="glass pane project-pane" aria-label="Project"><header class="pane-header">Project</header><div class="pane-body">
    <section class="pane-section"><small>PROJECT</small><h2>Raphael</h2><p id="project-line">Waiting for Raphael…</p></section>
    <section class="pane-section"><small>PIPELINE</small><nav id="pipeline-nav" aria-label="Pipeline">${TABS.filter(([id]) => id !== 'home').map(([id, label], i) => `<button class="tree-row" data-nav="${id}"><span class="stage-number">0${i + 1}</span><span class="stage-label">${label}</span><span class="stage-meta" data-stage-meta="${id}"></span></button>`).join('')}</nav></section>
    <section class="pane-section"><small>LIVE PROCESSES</small><div id="live-procs"></div></section>
    <section class="pane-section"><small>LATER</small><p>Keyed clip editor · planned for a later phase</p></section>
  </div></aside>
  <main>
    <div class="glass view-tabs"><span class="view-modes" role="group" aria-label="View" id="view-modes"></span><span id="view-title">The studio and Raphael at a glance</span><span id="link-badge" class="badge">Connecting…</span></div>
    <section id="viewport" class="viewport" aria-label="Viewport">
      <div class="view-body"><div id="primary-view" class="render-host"></div>
        <div class="view-caption"><strong id="camera-label">Raphael Studio</strong><span id="object-label">Home</span></div>
        <div id="viewer-message" role="status"></div>
      </div>
      <div class="viewport-footer"><span id="footer-left">Splat to Model's panels · the rebuild moves each tab over in turn</span><span id="footer-right"></span></div>
    </section>
    <section id="metrics" class="glass metrics"></section>
  </main>
  <aside class="inspector-column">
    <section class="glass pane outliner"><header class="pane-header" id="scene-title">Scene</header><div class="pane-body" id="scene-body"></div></section>
    <section class="glass pane inspector"><header class="pane-header">Properties</header><div class="pane-body" id="props-body"></div></section>
  </aside>
</div>
<footer class="status-bar glass"><span id="status" role="status">Ready</span><span class="local-pill" id="link-pill">● Connecting…</span><span id="frame-info"></span></footer>
<dialog id="modal"><div class="dialog-header"><h2 id="modal-title"></h2><button class="btn" data-action="close-modal" aria-label="Close dialog">×</button></div><div id="modal-content"></div></dialog>
<div id="toast" role="alert" hidden></div>`;
installCommands();
initAppearance();

// --- small UI helpers (as Splat's) ----------------------------------------------------------------
function modal(title: string, html: string) { $('#modal-title').textContent = title; $('#modal-content').innerHTML = html; $<HTMLDialogElement>('#modal').showModal(); }
let toastTimer: ReturnType<typeof setTimeout>;
function notify(message: string, error = false) {
  const t = $('#toast'); t.textContent = message; t.classList.toggle('error', error); t.hidden = false;
  clearTimeout(toastTimer); toastTimer = setTimeout(() => { t.hidden = true; }, error ? 6000 : 3200);
}
const status = (s: string) => { $('#status').textContent = s; };
const metrics = (cards: [string, string, string][]) => {
  $('#metrics').innerHTML = cards.map(([k, v, d]) => `<div><small>${escape(k)}</small><p><strong>${escape(v)}</strong><span>${escape(d)}</span></p></div>`).join('');
};

// --- tabs ----------------------------------------------------------------------------------------
const shell: Shell = {
  invoke: (cmd, args) => invoke(cmd, args),
  view: $('#primary-view'), scene: $('#scene-body'), sceneTitle: $('#scene-title'), props: $('#props-body'),
  title: (caption, sub) => { $('#camera-label').textContent = caption; $('#object-label').textContent = sub; },
  metrics: cards => metrics(cards),
  status: s => status(s),
  notify: (m, e) => notify(m, e),
  live: () => live,
};
const uis: Partial<Record<Tab, TabUi>> = { voice: voiceTab(shell), agent: agentTab(shell), character: characterTab(shell), avatars: avatarsTab(shell), animations: animsTab(shell), wheel: wheelTab(shell), vision: visionTab(shell) };

let core: CoreCanvas | null = null; // her thinking core, idling on the Home page

function selectTab(next: Tab) {
  uis[tab]?.leave?.();
  core?.dispose(); core = null;
  $('#viewer-message').classList.remove('home-status');
  tab = next;
  document.querySelectorAll<HTMLButtonElement>('.ribbon-tabs [data-tab]').forEach(b => {
    const on = b.dataset.tab === next; b.classList.toggle('selected', on); b.setAttribute('aria-selected', String(on)); b.tabIndex = on ? 0 : -1;
  });
  document.querySelectorAll<HTMLElement>('.ribbon-panel').forEach(p => { p.hidden = p.id !== `tools-${next}`; });
  document.querySelectorAll<HTMLButtonElement>('#pipeline-nav [data-nav]').forEach(b => b.classList.toggle('selected', b.dataset.nav === next));
  // leaving a tab: its panes and handlers go
  shell.view.innerHTML = ''; shell.scene.innerHTML = ''; shell.props.innerHTML = '';
  shell.props.oninput = shell.props.onchange = shell.view.onkeydown = shell.scene.onclick = shell.view.onclick = shell.scene.ondblclick = shell.props.onclick = null;
  render();
  const ui = uis[next];
  if (ui) {
    $('#viewer-message').hidden = true;
    $('#view-title').textContent = { voice: 'Her voice: engine, voice, speed and test lines', agent: 'Her chat model, its settings and test turns', character: 'Her bodies, outfits and forms', avatars: 'Avatar selection · her 3D bodies: Raphael, Rimuru and the extra avatars', animations: 'Clip slots, Mixamo takes and keyed clips', wheel: '8 fixed slots · a pose, a clip slot or one take each' }[next as string] ?? '';
    if (isTauri()) void ui.enter().catch(e => notify(String(e), true));
  }
}

function render() {
  renderLive();
  if (uis[tab]) return; // a tab module draws its own panes
  const label = TABS.find(([id]) => id === tab)![1];
  $('#object-label').textContent = label;
  if (tab === 'home') {
    $('#view-title').textContent = 'The studio and Raphael at a glance';
    if (!core) core = new CoreCanvas(shell.view);
    $('#viewer-message').hidden = false;
    $('#viewer-message').classList.add('home-status');
    $('#viewer-message').innerHTML = live.up
      ? `<strong>Connected to Raphael</strong><span>${escape(clientsLine())}</span>`
      : `<strong>Not connected</strong><span>${escape(live.why)}</span>`;
    $('#scene-title').textContent = 'Scene';
    $('#scene-body').innerHTML = `<div class="pane-section"><small>STUDIO</small><p>Rebuilt on Tauri with Splat to Model's glass panels and icons. The old studio's tabs move over one by one.</p></div>`;
    $('#props-body').innerHTML = `<div class="pane-section"><small>APPEARANCE</small><div class="prop-row"><span>Theme</span><button class="prop-value link" data-action="appearance">Appearance…</button></div></div>`;
  } else {
    $('#view-title').textContent = `${label}: moving over from the old studio`;
    $('#viewer-message').hidden = false;
    $('#viewer-message').innerHTML = `<strong>${escape(label)}</strong><span>This tab moves over in the next steps of the rebuild; until then the old studio (studio-rs) has it.</span>`;
    $('#scene-body').innerHTML = ''; $('#props-body').innerHTML = '';
  }
  const s = live.last['studio_status'];
  metrics([
    ['RAPHAEL', live.up ? 'Connected' : 'Offline', live.up ? `agent pid ${s?.agent_pid ?? '—'}` : live.why],
    ['CLIENTS', String(s?.clients?.length ?? 0), (s?.clients ?? []).join(', ') || 'none yet'],
    ['MODEL', s?.model ? String(s.model).split(':').pop()!.toUpperCase() : '—', s?.model ? `${s.model}${s.llm_host ? ` · on the ${s.llm_host}` : ''}` : 'from the agent'],
    ['STUDIO', `${Math.round(firstPaint)} ms`, 'to first paint'],
  ]);
}

function clientsLine() {
  const s = live.last['studio_status'];
  return s ? `Clients: ${(s.clients ?? []).join(', ') || 'none'} · Ollama ${s.ollama ? 'up' : 'down'}` : 'Waiting for its first status…';
}

/** The Live processes pane, from studio_status (as the old studio's left pane). */
function renderLive() {
  const s = live.last['studio_status'] ?? {};
  const pid = (name: string) => (s.procs ?? []).find((p: Json) => p.name === name)?.pid;
  const has = (role: string) => (s.clients ?? []).includes(role);
  const rows: [string, boolean, string][] = [
    ['raphael-agent', live.up, live.up ? `hub · pid ${s.agent_pid ?? '—'}` : 'not running'],
    ['overlay', has('overlay'), has('overlay') ? `connected${pid('overlay') ? ` · pid ${pid('overlay')}` : ''}` : 'not connected'],
    ['raphael-voice', has('voice'), has('voice') ? `connected${pid('voice') ? ` · pid ${pid('voice')}` : ''}` : 'not connected'],
    ['raphael-cat', !!pid('cat'), pid('cat') ? `running · pid ${pid('cat')}` : 'not running'],
    ['Ollama', !!s.ollama, s.ollama ? `${s.model ?? 'up'}${s.llm_host ? ` · ${s.llm_host}` : ''}` : 'not answering'],
    ...(pid('tunnel') ? [['home server tunnel', true, `ssh · pid ${pid('tunnel')}`] as [string, boolean, string]] : []),
  ];
  $('#live-procs').innerHTML = rows.map(([n, on, d]) => `<div class="tree-row"><span class="stage-number" style="color:${on ? 'var(--good)' : 'var(--warn)'}">●</span><span class="stage-label">${escape(n)}</span><span class="stage-meta">${escape(d)}</span></div>`).join('');
  $('#project-line').textContent = live.up ? 'Connected to her agent' : live.why;
  const pill = $('#link-pill'); pill.textContent = live.up ? '● Connected to Raphael' : `● ${live.why}`; pill.style.color = live.up ? 'var(--good)' : 'var(--warn)';
  const badge = $('#link-badge'); badge.textContent = live.up ? 'Live' : 'Offline'; badge.className = `badge ${live.up ? 'good' : 'bad'}`;
}

// --- the hub -------------------------------------------------------------------------------------
async function connectHub() {
  if (!isTauri()) { live.why = 'open in the studio app (no Tauri here)'; render(); return; }
  const snap = await invoke<Json>('hub_snapshot');
  live.up = snap.up; live.why = snap.why || live.why; live.last = snap.last ?? {};
  await listen<Json>('hub', e => {
    const p = e.payload;
    if (p.kind === 'up') { live.up = true; live.why = ''; status('Connected to Raphael'); }
    else if (p.kind === 'down') { live.up = false; live.why = p.why; live.last = {}; status(`Raphael: ${p.why}`); }
    else if (p.kind === 'msg' && p.m?.t) { live.last[p.m.t] = p.m; }
    render();
    if (p.kind === 'msg' && p.m?.t) uis[tab]?.hub(p.m);
    else uis[tab]?.hub({ t: 'studio_status' });
  });
  await listen('anims', () => uis[tab]?.hub({ t: 'anims' }));
  await listen('wheel', () => uis[tab]?.hub({ t: 'wheel' }));
  const wp = await invoke<string | null>('windows_wallpaper');
  if (wp) setDefaultWallpaper(convertFileSrc(wp));
  render();
}

// --- commands ------------------------------------------------------------------------------------
document.addEventListener('click', e => {
  const t = e.target as Element;
  const tabButton = t.closest<HTMLButtonElement>('[data-tab]');
  if (tabButton) return selectTab(tabButton.dataset.tab as Tab);
  const nav = t.closest<HTMLButtonElement>('[data-nav]');
  if (nav) return selectTab(nav.dataset.nav as Tab);
  const el = t.closest<HTMLButtonElement>('[data-action]');
  const action = el?.dataset.action;
  if (action && el && uis[tab]?.action(action, el)) return;
  switch (action) {
    case 'appearance': openAppearance(modal, notify); break;
    case 'wallpaper-default': void resetWallpaper().then(() => notify('Windows wallpaper restored')); break;
    case 'reload': location.reload(); break;
    case 'close-modal': $<HTMLDialogElement>('#modal').close(); break;
  }
});

// --- timing: first paint, then frame pacing for the first 20 s (studio.log) -------------------------
let firstPaint = 0;
requestAnimationFrame(() => {
  firstPaint = performance.now() - t0;
  log(`first paint ${Math.round(firstPaint)} ms after the page script started`);
  let frames = 0, worst = 0, last = performance.now(), windowStart = last, reports = 0;
  const tick = (now: number) => {
    frames++; worst = Math.max(worst, now - last); last = now;
    if (now - windowStart >= 10_000) {
      const fps = frames * 1000 / (now - windowStart);
      $('#frame-info').textContent = `${fps.toFixed(0)} fps`;
      log(`frames: ${fps.toFixed(1)} fps over 10 s, longest frame ${worst.toFixed(1)} ms`);
      frames = 0; worst = 0; windowStart = now;
      if (++reports >= 2) return;
    }
    requestAnimationFrame(tick);
  };
  requestAnimationFrame(tick);
});

selectTab(tab);
void connectHub().then(testFlags);

/** Testing flags (the old studio's): --tab <name> opens a tab; --demo-say picks Kokoro and says the line;
 *  --demo-agent changes two settings and sends a test turn, through the tabs' own controls. */
async function testFlags() {
  if (!isTauri()) return;
  const args = await invoke<string[]>('start_args');
  const at = args.indexOf('--tab');
  if (at >= 0 && TABS.some(([id]) => id === args[at + 1])) selectTab(args[at + 1] as Tab);
  const until = async (ok: () => boolean) => { for (let i = 0; i < 100 && !ok(); i++) await new Promise(r => setTimeout(r, 200)); return ok(); };
  const click = (sel: string) => document.querySelector<HTMLElement>(sel)?.click();
  if (args.includes('--demo-say') && await until(() => !!live.last['studio_voice'] && !!live.last['studio_status']?.clients?.includes('voice'))) {
    click('[data-action=voice-engine][data-engine=kokoro]');
    await new Promise(r => setTimeout(r, 600));
    click('#tools-voice [data-action=voice-say]');
    log('demo: Kokoro picked, Say pressed');
  }
  if (args.includes('--demo-agent') && await until(() => !!document.querySelector('#props-body [data-key=temperature]'))) {
    const set = (key: string, value: string) => { const el = document.querySelector<HTMLInputElement | HTMLSelectElement>(`#props-body [data-key=${key}]`)!; el.value = value; el.dispatchEvent(new Event('change', { bubbles: true })); };
    set('temperature', '0.55');
    await new Promise(r => setTimeout(r, 400));
    set('keep_alive', '10m');
    await new Promise(r => setTimeout(r, 400));
    const line = document.querySelector<HTMLInputElement>('#agent-line')!; line.value = "What's on tomorrow?";
    click('#tools-agent [data-action=agent-send]');
    log('demo: two settings changed, a test turn sent');
  }
  // --demo-anims: add Happy.fbx to Wave and Save; --demo-fbx <path>: add that FBX to the group studio-test
  if (args.includes('--demo-anims') && await until(() => !!document.querySelector('#props-body #add-take'))) {
    click('#scene-body [data-slot=Wave]');
    await until(() => document.querySelector('#props-body small')?.textContent?.includes('WAVE') ?? false);
    const sel = document.querySelector<HTMLSelectElement>('#add-take')!;
    const happy = [...sel.options].find(o => o.value.endsWith('Happy.fbx'));
    if (happy) { sel.value = happy.value; click('#props-body [data-action=anim-add]'); }
    await until(() => !!document.querySelector('#props-body [data-take$="Happy.fbx"]'));
    click('#props-body [data-take$="Happy.fbx"]');
    await new Promise(r => setTimeout(r, 800));
    click('#props-body [data-action=anim-save]');
    log('demo: Happy.fbx added to Wave, previewed, saved');
  }
  // --demo-wheel: slot 8 = one take (Happy.fbx), render its icon, then Apply
  if (args.includes('--demo-wheel') && await until(() => !!document.querySelector('#props-body [data-kind=take]'))) {
    click('#scene-body [data-slot="7"]');
    await until(() => document.querySelector('#props-body small')?.textContent?.includes('SLOT 8') ?? false);
    click('#props-body [data-kind=take]');
    await until(() => !!document.querySelector('#w-arg option[value$="Happy.fbx"]'));
    const arg = document.querySelector<HTMLSelectElement>('#w-arg')!; arg.value = [...arg.options].find(o => o.value.endsWith('Happy.fbx'))!.value; arg.dispatchEvent(new Event('change', { bubbles: true }));
    await new Promise(r => setTimeout(r, 500));
    const label = document.querySelector<HTMLInputElement>('#w-label')!; label.value = 'Happy take'; label.dispatchEvent(new Event('change', { bubbles: true }));
    await new Promise(r => setTimeout(r, 500));
    click('#props-body [data-action=wheel-render]');
    await until(() => (document.querySelector('#props-body .note.good')?.textContent ?? '').includes('rendered'));
    click('#props-body [data-action=wheel-apply]');
    log('demo: slot 8 = Happy.fbx, icon rendered, applied');
  }
  const fbx = args.indexOf('--demo-fbx');
  if (fbx >= 0 && args[fbx + 1]) {
    const v = await invoke<Json>('anims_add_fbx', { path: args[fbx + 1], group: 'studio-test' });
    log(`demo: importing ${args[fbx + 1]}: ${v.note}`);
  }
}

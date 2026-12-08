// The Avatars tab ("Avatar selection"): the extra 3D bodies converted from Rise of Eros personas
// (overlay3d/tools/import_avatars.ps1 → models/avatars/avatars.json). Scene lists them by family with
// the game's icons; the viewport previews the picked one in three.js playing a clip slot (Idle is the
// avatar's own idle, the rest are Raphael's takes). Her own 3D bodies (Raphael, Rimuru) head the list; Wear sends `outfit avatar-<id>` (keep), which the
// overlay knows from the same manifest. The logic is studio-core::avatars in the backend.
import { convertFileSrc } from '@tauri-apps/api/core';
import { escape, type Json, type Shell, type TabUi } from './tabs';
import { VrmViewer, type Take } from './viewer3d';

export function avatarsTab(shell: Shell): TabUi {
  let v: Json | null = null;
  let viewer: VrmViewer | null = null;
  let shown = ''; // "<vrm>|<slot>" in the viewport now
  let grid = true;
  let filter = '';

  const load = async () => { v = await shell.invoke('avatars_view'); render(); };
  const pick = async (p: Json) => { v = await shell.invoke('avatars_pick', { pick: p }); render(); };
  const send = async (m: Json) => {
    try { await shell.invoke('send', { msg: m }); } catch (e) { shell.notify(String(e), true); }
  };
  const all = () => ((v?.families ?? []) as Json[]).flatMap(f => f.avatars as Json[]);
  const selected = () => all().find(a => a.selected);

  async function preview() {
    const a = selected();
    if (!a) { viewer?.dispose(); viewer = null; shown = ''; shell.view.innerHTML = `<div class="note-center">${escape(v?.note || 'No avatars yet: run overlay3d\\tools\\import_avatars.ps1')}</div>`; return; }
    const want = `${a.vrm}|${v!.slot}`;
    if (want === shown) return;
    shown = want;
    if (!viewer) {
      shell.view.innerHTML = `<div class="render-host" id="vrm-host"></div><div class="note-center" id="vrm-note">Loading the avatar…</div>`;
      viewer = new VrmViewer(shell.view.querySelector('#vrm-host')!);
      viewer.setGrid(grid);
    }
    const note = shell.view.querySelector<HTMLElement>('#vrm-note')!;
    note.hidden = false; note.classList.remove('note-corner'); note.textContent = `Loading ${a.persona}…`;
    const t0 = performance.now();
    try {
      await viewer.load(convertFileSrc(a.vrm), !a.own, a.own ? undefined : {  // GAA's skin and hair shading
        json: convertFileSrc(a.vrm.replace(/\.vrm$/i, '.shading.json')),
        asset: rel => convertFileSrc(a.vrm.replace(/[^\\/]+$/, '') + rel.replace(/\//g, '\\')),
      }); // her own bodies keep the shoulder fit, no calibration
      if (shown !== want) return; // picked another meanwhile
      const s = await shell.invoke<Json>('avatars_takes');
      const takes: Take[] = (s.takes as Json[]).map(t => ({ ...t, url: convertFileSrc(t.path) } as Take));
      const failed = await viewer.play(takes, s.loop, s.vary);
      viewer.frame();
      note.hidden = !(takes.length === 0 || failed.length);
      note.classList.toggle('note-corner', failed.length > 0 && takes.length > failed.length);
      note.textContent = takes.length === 0 ? `${v!.slot} is keyed in clips.gd (Godot only): rest pose here`
        : takes.length === failed.length ? `None of ${v!.slot}'s takes loaded: ${failed.join('; ')}` : `Skipped ${failed.map(f => f.split(':')[0]).join(', ')}`;
      shell.status(`${a.character} · ${a.persona}: ${v!.slot} (${s.own ? 'her own idle' : 'Raphael’s takes'}, ${takes.length}) in ${Math.round(performance.now() - t0)} ms`);
      void shell.invoke('log', { msg: `avatars: ${a.id} with ${v!.slot} (${takes.length} takes${s.own ? ', own' : ''}) in ${Math.round(performance.now() - t0)} ms` });
    } catch (e) {
      note.hidden = false; note.textContent = `The 3D preview failed: ${String(e)}`;
    }
  }

  function card(a: Json) {
    const src = a.icon || a.portrait; // the game's roster icon, as GAA's persona list shows it
    const img = src ? `<img src="${convertFileSrc(src)}" alt="" loading="lazy">` : `<span class="avatar-blank"></span>`;
    const sub = `${a.id.replace(/_hd$/, '')}${a.height_m ? ` · ${Number(a.height_m).toFixed(2)} m` : ''}`;
    return `<button class="avatar-card${a.selected ? ' selected' : ''}${a.wearing ? ' wearing' : ''}" data-avatar="${escape(a.id)}" title="${escape(`${a.character} · ${a.persona}`)}">${img}<span class="avatar-text"><span class="avatar-name">${escape(a.persona)}</span><span class="avatar-sub">${escape(sub)}</span></span>${a.wearing ? '<span class="avatar-badge">wearing</span>' : ''}</button>`;
  }

  function scene() {
    const q = filter.trim().toLowerCase();
    const fams = ((v?.families ?? []) as Json[]).map((f): Json => ({ ...f, avatars: (f.avatars as Json[]).filter(a => !q || `${f.character} ${a.persona} ${a.id}`.toLowerCase().includes(q)) })).filter(f => f.avatars.length);
    shell.sceneTitle.textContent = `Avatar selection · ${v?.count ?? 0}`;
    const list = fams.map(f => `<div class="group-label">${f.family === 'raphael' ? 'RAPHAEL · her own bodies' : `${escape((f.character || f.family).toUpperCase())} · ${escape(f.family)}`}</div><div class="avatar-grid">${f.avatars.map(card).join('')}</div>`).join('')
      || `<p class="note">${v?.count ? 'No avatar matches the filter' : escape(v?.note || 'No avatars yet: run overlay3d\\tools\\import_avatars.ps1')}</p>`;
    const keep = document.activeElement?.id === 'avatar-filter';
    shell.scene.innerHTML = `<div class="pane-section"><input id="avatar-filter" class="field-sm" placeholder="Filter by name…" value="${escape(filter)}"></div><div class="pane-section">${list}</div>`;
    if (keep) { const i = shell.scene.querySelector<HTMLInputElement>('#avatar-filter')!; i.focus(); i.setSelectionRange(i.value.length, i.value.length); }
  }

  function props() {
    const a = selected();
    const up = shell.live().up;
    const opt = (vals: string[], cur: string) => vals.map(x => `<option value="${escape(x)}"${x === cur ? ' selected' : ''}>${escape(x)}${x === 'Idle' && !a?.own ? ' (her own)' : ''}</option>`).join('');
    shell.props.innerHTML = a ? `<div class="pane-section"><small>AVATAR</small>
        ${a.portrait ? `<img class="avatar-portrait" src="${convertFileSrc(a.portrait)}" alt="">` : ''}
        <div class="prop-row"><span>Character</span><span class="prop-value">${escape(a.character)}</span></div>
        <div class="prop-row"><span>Persona</span><span class="prop-value">${escape(a.persona)}</span></div>
        <div class="prop-row"><span>Model</span><span class="prop-value">${escape(a.own ? String(a.vrm).split(/[\\/]/).pop() : a.id)}${a.height_m ? ` · ${Number(a.height_m).toFixed(2)} m` : ''}</span></div>
        <div class="prop-row"><label for="av-slot">Preview clip</label><select id="av-slot" data-key="slot">${opt(v!.slots?.length ? v!.slots : ['Idle'], v!.slot)}</select></div>
        <div class="button-row"><button class="btn primary" data-action="avatar-wear"${up && !a.wearing ? '' : ' disabled'}>${a.wearing ? 'Wearing' : 'Wear'}</button>
        <button class="btn" data-action="avatar-back"${up && v!.wearing !== 'raphael' ? '' : ' disabled'}>Back to Raphael</button></div>
        <p class="note">${a.own ? `Wear switches her desktop body to ${escape(a.persona)} (about 3 s) and keeps it next time. Its outfits and forms are in the Character tab.` : 'Wear switches her desktop body to this avatar (about 3 s) and keeps it next time. She idles with the avatar’s own clip and plays Raphael’s takes for everything else.'}${up ? '' : ' Not connected to Raphael.'}</p></div>`
      : `<div class="pane-section"><p class="note">Pick an avatar on the left.</p></div>`;
  }

  function render() {
    if (!v) return;
    const a = selected();
    shell.title(a ? `${a.character} · ${a.persona}` : 'Avatars', a ? `${a.id} · ${v.slot}${v.slot === 'Idle' && !a.own ? ' (own idle)' : ''}` : 'Avatar selection');
    scene(); props(); void preview();
    shell.metrics([
      ['AVATARS', String(v.count ?? 0), `${(v.families ?? []).length} families`],
      ['WEARING', v.wearing ? (all().find(x => x.wearing)?.persona ?? v.wearing) : (v.worn || '—'), v.wearing ? (all().find(x => x.wearing)?.own ? 'her own body' : 'an avatar') : ''],
      ['SELECTED', a?.persona ?? '—', a?.character ?? ''],
      ['CLIP', v.slot ?? 'Idle', v.slot === 'Idle' && !a?.own ? 'the avatar’s own idle' : 'Raphael’s takes'],
    ]);
  }

  /** The outfit "Back to Raphael" wears: raphael if she has it, else her first non-avatar outfit. */
  async function raphaelOutfit() {
    const c = await shell.invoke<Json>('character_view');
    const names = ((c.outfits ?? []) as Json[]).map(o => String(o.name)).filter(n => !n.startsWith('avatar-'));
    return names.includes('raphael') ? 'raphael' : names[0];
  }

  return {
    async enter() {
      shown = '';
      shell.scene.onclick = ev => { const b = (ev.target as Element).closest<HTMLElement>('[data-avatar]'); if (b) void pick({ id: b.dataset.avatar }); };
      shell.scene.ondblclick = ev => { const b = (ev.target as Element).closest<HTMLElement>('[data-avatar]'); const o = b && all().find(x => x.id === b.dataset.avatar)?.outfit; if (o && shell.live().up) void send({ t: 'outfit', outfit: o, keep: true }); };
      shell.scene.oninput = ev => { const i = ev.target as HTMLInputElement; if (i.id === 'avatar-filter') { filter = i.value; scene(); } };
      shell.props.onchange = ev => { const el = ev.target as HTMLSelectElement; if (el.dataset.key === 'slot') void pick({ slot: el.value }); };
      await load();
    },
    leave() { viewer?.dispose(); viewer = null; shown = ''; shell.scene.oninput = null; },
    hub(m) { if (['outfit_state', 'studio_character', 'studio_status'].includes(m.t)) void load(); },
    action(name) {
      const a = selected();
      switch (name) {
        case 'avatar-wear': if (a) void send({ t: 'outfit', outfit: a.outfit, keep: true }); return true;
        case 'avatar-back': void raphaelOutfit().then(o => { if (o) void send({ t: 'outfit', outfit: o, keep: true }); }); return true;
        case 'avatar-reload': shown = ''; void pick({ reload: true }); return true;
        case 'avatar-frame': viewer?.frame(); return true;
        case 'avatar-grid': grid = !grid; viewer?.setGrid(grid); return true;
      }
      return false;
    },
  };
}

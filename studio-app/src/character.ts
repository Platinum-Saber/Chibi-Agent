// The Character tab: a card per character with its variants (Wear keeps one in character.toml), the
// selected outfit's look (character_patch), and a stage: the sprite pack image for a drawn outfit, her
// VRM in three.js for a 3D one, playing the mood picked under it. Her body and form on the desktop are
// in the ribbon. The logic is studio-core::character in the backend.
import { convertFileSrc } from '@tauri-apps/api/core';
import { busy, escape, face, range, type Json, type Shell, type TabUi } from './tabs';
import { VrmViewer, msaaSetting, saveMsaa, type Take } from './viewer3d';

export function characterTab(shell: Shell): TabUi {
  let v: Json | null = null;
  let viewer: VrmViewer | null = null;
  let shown = ''; // what the viewport shows now: "img:<path>", "vrm:<path>|<mood>" or a note
  let grid = true;
  let yaw = 0;

  const load = async (force = true) => { v = await shell.invoke('character_view'); render(force); };
  const pick = async (p: Json) => { v = await shell.invoke('character_pick', { pick: p }); render(true); };
  const look = async (p: Json) => {
    try { v = await shell.invoke('character_look', { look: p }); render(true); }
    catch (e) { shell.notify(String(e), true); }
  };
  const send = async (m: Json) => {
    try { await shell.invoke('send', { msg: m }); } catch (e) { shell.notify(String(e), true); }
  };

  function gizmoMarkup() {
    return `<div class="axis-gizmo" role="group" aria-label="Orientation · Y up"><svg viewBox="0 0 108 108" aria-hidden="true"><circle cx="54" cy="54" r="2" fill="#b7c9dc"/>${['x', 'y', 'z'].map(a => `<line data-axis-line="${a}" x1="54" y1="54" x2="54" y2="54"/>`).join('')}</svg>${['x', 'y', 'z'].flatMap(a => [1, -1].map(sign => `<button data-axis="${a}" data-sign="${sign}" class="${sign < 0 ? 'negative-axis' : ''}" aria-label="View from ${sign > 0 ? '+' : '−'}${a.toUpperCase()}">${sign > 0 ? a.toUpperCase() : ''}</button>`)).join('')}</div>`;
  }

  function updateGizmo() {
    if (!viewer) return;
    for (const a of viewer.orientation()) {
      const node = shell.view.querySelector<HTMLElement>(`.axis-gizmo [data-axis=${a.axis}][data-sign="${a.sign}"]`);
      if (!node) continue;
      node.style.left = `${a.x}px`; node.style.top = `${a.y}px`;
      node.style.zIndex = String(20 + Math.round(a.depth * 10)); node.style.opacity = String(a.depth < 0 ? 0.7 : 1);
      if (a.sign > 0) shell.view.querySelector(`[data-axis-line=${a.axis}]`)?.setAttribute('x2', String(a.x)), shell.view.querySelector(`[data-axis-line=${a.axis}]`)?.setAttribute('y2', String(a.y));
    }
  }

  const words = (s: string) => { const t = s.replace(/_/g, ' '); return t.charAt(0).toUpperCase() + t.slice(1); };

  /** The outfits by character, in the overlay's order, Raphael first; avatars stay in their own tab. */
  function characters(): { id: string; name: string; card: Json; outfits: Json[] }[] {
    const out = new Map<string, { id: string; name: string; card: Json; outfits: Json[] }>();
    for (const o of v!.outfits as Json[]) {
      if (String(o.name).startsWith('avatar-') && !o.wearing) continue;
      const c = out.get(o.character) ?? { id: o.character, name: o.character_name, card: o, outfits: [] as Json[] };
      c.outfits.push(o);
      if (/[\\/]expressions[\\/]/.test(o.picture ?? '') || !c.card.picture) c.card = o; // a drawn face reads best small
      out.set(o.character, c);
    }
    for (const c of out.values()) c.outfits.sort((a, b) => Number(b.kind === '2d') - Number(a.kind === '2d')); // drawn, then 3D
    const first = ['raphael', 'rimuru'];
    return [...out.values()].sort((a, b) => (first.indexOf(a.id) + 1 || 9) - (first.indexOf(b.id) + 1 || 9));
  }

  function gallery(): string {
    return characters().map(c => {
      const on = c.outfits.some(o => o.name === v!.selected);
      // a card picks the kind (drawn or 3D) shown now, when the character has it
      const like = c.outfits.find(o => o.kind === (v!.outfits as Json[]).find(o => o.name === v!.selected)?.kind) ?? c.outfits[0];
      return `<div class="char-card${on ? ' selected' : ''}"><button class="char-pick" data-outfit="${escape(on ? v!.selected : like.name)}" aria-pressed="${on}" aria-label="${escape(c.name)}"></button>${face(c.card)}<strong>${escape(c.name)}</strong>
        <span class="chips">${c.outfits.map(o => `<button class="chip${o.name === v!.selected ? ' on' : ''}" data-outfit="${escape(o.name)}"${o.wearing ? ' title="She wears this now"' : ''}>${o.wearing ? '<i></i>' : ''}${escape(o.variant)}</button>`).join('')}</span></div>`;
    }).join('');
  }

  /** The moods under the stage: one chip per look (walking and wander are the same one). */
  function moodBar(): string {
    const seen = new Set<string>();
    return (v!.moods as Json[]).filter(m => { const k = `${m.motion}|${m.expression}`; const dup = seen.has(k) && m.name !== v!.mood; seen.add(k); return !dup; })
      .map(m => `<button class="chip${m.name === v!.mood ? ' on' : ''}" data-mood="${escape(m.name)}">${escape(words(m.name))}</button>`).join('');
  }

  function stage(html: string) {
    shell.view.innerHTML = `<div class="char-stage">${html}</div><div class="mood-bar" role="group" aria-label="Mood"></div>`;
  }

  function dropViewer() { viewer?.dispose(); viewer = null; }

  /** The viewport: the sprite image, the 3D viewer, or a note. Rebuilt only when that changes. */
  async function preview() {
    if (!v) return;
    const rig = v.rig, mood = (v.moods as Json[]).find(m => m.name === v!.mood);
    if (rig.kind === 'sprites') {
      const want = `img:${v.preview_image ?? ''}`;
      if (want === shown) return;
      dropViewer(); shown = want;
      stage(v.preview_image
        ? `<div class="sprite-view"><img src="${convertFileSrc(v.preview_image)}" alt="${escape(v.selected)} · ${escape(v.mood)}"></div>`
        : `<div class="note-center">No image in the sprite pack for this mood</div>`);
      return;
    }
    if (rig.kind !== 'godot') {
      dropViewer(); shown = `note:${rig.kind}`;
      stage(`<div class="note-center">${rig.kind ? `A ${escape(rig.kind)} rig: no preview in the studio` : 'No model for this outfit and form'}</div>`);
      return;
    }
    const want = `vrm:${rig.path}|${v.mood}`;
    if (want === shown) return;
    shown = want;
    if (!viewer) {
      stage(`<div class="render-host" id="vrm-host"></div>${gizmoMarkup()}<div class="note-center" id="vrm-note">Loading her 3D body…</div>`);
      viewer = new VrmViewer(shell.view.querySelector('#vrm-host')!);
      viewer.onFrame = updateGizmo;
      viewer.setGrid(grid); viewer.setYaw(yaw);
    }
    const note = shell.view.querySelector<HTMLElement>('#vrm-note')!;
    const t0 = performance.now();
    try {
      const h = await viewer.load(convertFileSrc(rig.path));
      const slot = mood?.motion || 'Idle';
      const s = await shell.invoke<Json>('character_takes', { slot });
      const takes: Take[] = (s.takes as Json[]).map(t => ({ ...t, url: convertFileSrc(t.path) } as Take));
      const failed = await viewer.play(takes, s.loop, s.vary);
      viewer.expression(mood?.expression || 'neutral');
      // a take three's FBXLoader can't read is skipped (she plays the others): say so in a corner
      note.hidden = !(takes.length === 0 || failed.length);
      note.classList.toggle('note-corner', failed.length > 0 && takes.length > failed.length);
      note.textContent = takes.length === 0 ? `${slot} is keyed in clips.gd (Godot only): her rest pose here`
        : takes.length === failed.length ? `None of ${slot}'s takes loaded: ${failed.join('; ')}` : `Skipped ${failed.map(f => f.split(':')[0]).join(', ')} (three.js can't read that FBX); the desktop still plays it`;
      if (failed.length) void shell.invoke('log', { msg: `character: takes not loaded: ${failed.join('; ')}` });
      if (viewer.fixed.length) void shell.invoke('log', { msg: `character: unlit alpha-cut material(s): ${viewer.fixed.join(', ')}` });
      void shell.invoke('log', { msg: `character: ${rig.path.split(/[\\/]/).pop()} (${h.toFixed(2)} m) with ${slot} (${takes.length} takes) in ${Math.round(performance.now() - t0)} ms` });
    } catch (e) {
      note.hidden = false; note.textContent = `The 3D preview failed: ${String(e)}`;
    }
  }

  function render(force: boolean) {
    if (!v) return;
    const w = v.worn, rig = v.rig, l = v.look, up = shell.live().up;
    const all = v.outfits as Json[], sel = all.find(o => o.name === v!.selected);
    const name = sel ? `${sel.character_name} · ${sel.variant}` : v.selected;
    shell.title(sel?.character_name ?? 'Character', sel ? `${sel.variant}${v.form === 'serious' ? ' · serious form' : ''} · ${words(v.mood)}` : '');
    void preview();
    const bar = shell.view.querySelector('.mood-bar'); // drawn with the stage (preview builds it before its first await)
    if (bar) bar.innerHTML = moodBar();
    shell.modes.innerHTML = `<span class="modes-label">Preview</span>${[['chibi', 'Everyday'], ['serious', 'Serious']].map(([f, t]) => `<button class="btn plain${(v!.form === 'serious') === (f === 'serious') ? ' checked' : ''}" data-action="char-preview" data-form="${f}">${t}</button>`).join('')}`;
    shell.hint(rig.kind === 'godot' ? 'Drag to turn · right-drag to move · scroll to zoom' : '');
    // the ribbon shows what she is on the desktop
    for (const b of document.querySelectorAll<HTMLElement>('#tools-character [data-body], #tools-character [data-form]')) {
      b.classList.toggle('checked', up && (b.dataset.body ? b.dataset.body === w.body : (b.dataset.form === 'serious') === (w.form === 'serious')));
    }
    const can = up && !!sel && !sel.wearing;
    for (const b of document.querySelectorAll<HTMLButtonElement>('#tools-character [data-action=char-wear]')) b.disabled = !can;
    shell.sceneTitle.textContent = 'Characters';
    const at = shell.scene.querySelector('.char-list')?.scrollTop ?? 0;
    shell.scene.innerHTML = all.length ? `<div class="char-list">${gallery()}</div>
      <button class="btn wear" data-action="char-wear"${can ? '' : ' disabled'}>${sel?.wearing ? `Wearing ${escape(name)}` : `Wear ${escape(name)}`}</button>`
      : `<p class="note">${up ? 'Waiting for her overlay…' : 'Start Raphael to see her characters.'}</p>`;
    const list = shell.scene.querySelector('.char-list');
    if (list) {
      list.scrollTop = at;
      if (force) list.querySelector('.selected')?.scrollIntoView({ block: 'nearest' });
    }
    if (force || !busy(shell.props)) {
      const has = v.has_character;
      shell.props.innerHTML = `<div class="pane-section"><small>${escape(name || 'Look')}</small>
        <div class="prop-row"><span>Height</span>${range('height', l.height, 160, 640, 1, ' px', !has)}</div>
        <div class="prop-row"><span>Walk speed</span>${range('walk', l.walk, 30, 240, 1, ' px/s', !has)}</div>
        ${v.has_sword ? `<label class="check-row"><input type="checkbox" data-key="sword"${l.sword ? ' checked' : ''}${has ? '' : ' disabled'}> Sheathed sword at her hip</label>` : ''}</div>
        ${rig.kind === 'godot' ? `<div class="pane-section"><small>3D preview</small>
        <div class="prop-row"><span>Turn</span>${range('yaw', yaw, 0, 359, 1, '°')}</div>
        <div class="prop-row"><span>Smooth edges</span><span class="seg">${[[0, 'Off'], [2, '2×'], [4, '4×'], [8, '8×']].map(([n, l]) => `<button class="btn plain${msaaSetting() === n ? ' checked' : ''}" data-action="char-msaa" data-msaa="${n}">${l}</button>`).join('')}</span></div></div>` : ''}
        <div class="pane-section"><small>Her text panel</small>
        <div class="prop-row"><span>Font size</span>${range('font_size', l.font_size, 8, 20, 0.5, ' pt', !has)}</div></div>
        <p class="note">Height, walk speed and font size change on the desktop at once and are kept.</p>
        ${v.note ? `<p class="note warn">${escape(v.note)}</p>` : ''}`;
    }
    shell.metrics([]);
  }

  return {
    async enter() {
      shown = '';
      shell.props.oninput = ev => {
        const r = ev.target as HTMLInputElement;
        if (r.type !== 'range') return;
        const o = r.parentElement?.querySelector('output'); if (o) o.textContent = r.value + (r.dataset.key === 'yaw' ? '°' : r.dataset.key === 'height' ? ' px' : r.dataset.key === 'walk' ? ' px/s' : ' pt');
        if (r.dataset.key === 'yaw') { yaw = Number(r.value); viewer?.setYaw(yaw); }
      };
      shell.props.onchange = ev => {
        const el = ev.target as HTMLInputElement | HTMLSelectElement;
        const key = el.dataset.key; if (!key || key === 'yaw') return;
        void look({ [key]: el instanceof HTMLInputElement && el.type === 'checkbox' ? el.checked : Number(el.value) });
      };
      shell.scene.onclick = ev => { const b = (ev.target as Element).closest<HTMLElement>('[data-outfit]'); if (b) void pick({ selected: b.dataset.outfit }); };
      shell.scene.ondblclick = ev => { const b = (ev.target as Element).closest<HTMLElement>('[data-outfit]'); if (b && shell.live().up) void send({ t: 'outfit', outfit: b.dataset.outfit, keep: true }); };
      shell.view.onclick = ev => {
        const m = (ev.target as Element).closest<HTMLElement>('[data-mood]'); if (m) return void pick({ mood: m.dataset.mood });
        const b = (ev.target as Element).closest<HTMLElement>('[data-axis]'); if (b && viewer) viewer.view(b.dataset.axis as any, Number(b.dataset.sign));
      };
      await load();
    },
    leave() { dropViewer(); shown = ''; shell.scene.ondblclick = null; shell.view.onclick = null; },
    hub(m) { if (['studio_character', 'outfit_state', 'character_state', 'studio_status'].includes(m.t)) void load(false); },
    action(name, el) {
      switch (name) {
        case 'char-wear': if (v?.selected) void send({ t: 'outfit', outfit: v.selected, keep: true }); return true;
        case 'char-body': if (v && v.worn.body !== el.dataset.body) void send({ t: 'body', body: el.dataset.body }); return true;
        case 'char-form': if (v && v.worn.form !== el.dataset.form) void send({ t: 'form', form: el.dataset.form }); return true;
        case 'char-preview': void pick({ form: el.dataset.form }); return true;
        case 'char-frame': viewer?.frame(); return true;
        case 'char-msaa': {
          const n = Number(el.dataset.msaa); saveMsaa(n);
          const used = viewer?.setMsaa(n) ?? n;
          el.parentElement?.querySelectorAll('[data-msaa]').forEach(b => b.classList.toggle('checked', b === el));
          shell.status(used === n ? `Antialias: ${n ? `${n}× MSAA` : 'off'} (the Animations tab uses it too)` : `This GPU allows ${used}× at most`);
          return true;
        }
        case 'char-grid': grid = !grid; viewer?.setGrid(grid); el.classList.toggle('checked', grid); return true;
      }
      return false;
    },
  };
}

// The Character tab: her outfits (Wear keeps one in character.toml), body and form, the selected
// outfit's look (character_patch), and a preview: the sprite pack image for a drawn outfit, her VRM in
// three.js for a 3D one, playing the mood's clip. The logic is studio-core::character in the backend.
import { convertFileSrc } from '@tauri-apps/api/core';
import { busy, escape, range, type Json, type Shell, type TabUi } from './tabs';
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

  function dropViewer() { viewer?.dispose(); viewer = null; }

  /** The viewport: the sprite image, the 3D viewer, or a note. Rebuilt only when that changes. */
  async function preview() {
    if (!v) return;
    const rig = v.rig, mood = (v.moods as Json[]).find(m => m.name === v!.mood);
    if (rig.kind === 'sprites') {
      const want = `img:${v.preview_image ?? ''}`;
      if (want === shown) return;
      dropViewer(); shown = want;
      shell.view.innerHTML = v.preview_image
        ? `<div class="sprite-view"><img src="${convertFileSrc(v.preview_image)}" alt="${escape(v.selected)} · ${escape(v.mood)}"></div>`
        : `<div id="viewer-message-2" class="note-center">No image in the sprite pack for this mood</div>`;
      return;
    }
    if (rig.kind !== 'godot') {
      dropViewer(); shown = `note:${rig.kind}`;
      shell.view.innerHTML = `<div class="note-center">${rig.kind ? `A ${escape(rig.kind)} rig: no preview in the studio` : 'No rig for this outfit and form'}</div>`;
      return;
    }
    const want = `vrm:${rig.path}|${v.mood}`;
    if (want === shown) return;
    shown = want;
    if (!viewer) {
      shell.view.innerHTML = `<div class="render-host" id="vrm-host"></div>${gizmoMarkup()}<div class="note-center" id="vrm-note">Loading her 3D body…</div>`;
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
    const w = v.worn, rig = v.rig, l = v.look;
    const mood = (v.moods as Json[]).find(m => m.name === v!.mood);
    shell.title(v.selected || 'Character', `${v.selected} · ${v.form} form · ${rig.kind || 'no'} rig ${String(rig.path).split(/[\\/]/).pop() ?? ''}${mood ? ` · ${mood.name} (${mood.motion} / ${mood.expression})` : ''}`);
    void preview();
    // Scene: the outfits
    shell.sceneTitle.textContent = 'Outfits';
    shell.scene.innerHTML = `<div class="pane-section">${(v.outfits as Json[]).filter(o => !String(o.name).startsWith('avatar-') || o.wearing).map(o => `<button class="tree-row${o.name === v!.selected ? ' selected' : ''}" data-outfit="${escape(o.name)}"><span class="label">${escape(o.name)}</span><span class="meta">${escape(o.kind)}${o.wearing ? ' · wearing' : ''}</span></button>`).join('') || `<p>${shell.live().up ? 'Waiting for the overlay…' : 'Not connected to Raphael'}</p>`}
      <div class="button-row"><button class="btn primary" data-action="char-wear"${v.selected && v.selected !== w.outfit && shell.live().up ? '' : ' disabled'}>Wear</button><span class="note">and keep it (character.toml)</span></div></div>`;
    if (force || !busy(shell.props)) {
      const opt = (vals: string[], cur: string) => vals.map(x => `<option value="${escape(x)}"${x === cur ? ' selected' : ''}>${escape(x)}</option>`).join('');
      const has = v.has_character;
      shell.props.innerHTML = `<div class="pane-section"><small>HER</small>
        <div class="prop-row"><span>Body</span><span class="seg"><button class="btn${w.body === '2d' ? ' checked' : ''}" data-action="char-body" data-body="2d">2D</button><button class="btn${w.body === '3d' ? ' checked' : ''}" data-action="char-body" data-body="3d">3D</button></span></div>
        <div class="prop-row"><span>Form</span><span class="seg"><button class="btn${w.form !== 'serious' ? ' checked' : ''}" data-action="char-form" data-form="chibi">Chibi</button><button class="btn${w.form === 'serious' ? ' checked' : ''}" data-action="char-form" data-form="serious">Serious</button></span></div></div>
        <div class="pane-section"><small>OUTFIT · ${escape(v.selected || '—')}</small>
        <div class="prop-row"><span>Preview</span><span class="seg"><button class="btn${v.form !== 'serious' ? ' checked' : ''}" data-action="char-preview" data-form="chibi">Chibi</button><button class="btn${v.form === 'serious' ? ' checked' : ''}" data-action="char-preview" data-form="serious">Serious</button></span></div>
        <div class="prop-row"><label for="c-mood">Mood</label><select id="c-mood" data-key="mood">${opt((v.moods as Json[]).map(m => m.name), v.mood)}</select></div>
        ${rig.kind === 'godot' ? `<div class="prop-row"><span>Turn</span>${range('yaw', yaw, 0, 359, 1, '°')}</div>
        <div class="prop-row"><span>Antialias</span><span class="seg">${[[0, 'Off'], [2, '2×'], [4, '4×'], [8, '8×']].map(([n, l]) => `<button class="btn${msaaSetting() === n ? ' checked' : ''}" data-action="char-msaa" data-msaa="${n}">${l}</button>`).join('')}</span></div>` : ''}
        <div class="prop-row"><span>Height</span>${range('height', l.height, 160, 640, 1, ' dip', !has)}</div>
        <div class="prop-row"><span>Walk pace</span>${range('walk', l.walk, 30, 240, 1, ' dip/s', !has)}</div>
        ${rig.kind === 'sprites' ? `<label class="check-row"><input type="checkbox" data-key="sword"${l.sword ? ' checked' : ''}${has ? '' : ' disabled'}> Sheathed sword at her hip</label>` : ''}</div>
        <div class="pane-section"><small>TEXT PANEL</small>
        <div class="prop-row"><span>Font size</span>${range('font_size', l.font_size, 8, 20, 0.5, ' pt', !has)}</div>
        <p class="note">Changes apply to her at once and are saved in her character.toml. Double-click an outfit to wear it.</p>
        ${v.note ? `<p class="note warn">${escape(v.note)}</p>` : ''}</div>`;
    }
    shell.metrics([
      ['WEARING', w.outfit || '—', `${w.body || '?'} · ${w.form || 'chibi'}`],
      ['HEIGHT', `${l.height} dip`, `${v.selected} (selected)`],
      ['WALK', `${l.walk} dip/s`, 'walking home, wandering'],
      ['PREVIEW', rig.kind === 'godot' ? '3D' : rig.kind === 'sprites' ? '2D' : '—', rig.kind === 'godot' ? 'three.js + three-vrm, Mixamo takes' : rig.kind === 'sprites' ? 'the sprite pack image' : 'no preview'],
    ]);
  }

  return {
    async enter() {
      shown = '';
      shell.props.oninput = ev => {
        const r = ev.target as HTMLInputElement;
        if (r.type !== 'range') return;
        const o = r.parentElement?.querySelector('output'); if (o) o.textContent = r.value + (r.dataset.key === 'yaw' ? '°' : r.dataset.key === 'height' ? ' dip' : r.dataset.key === 'walk' ? ' dip/s' : ' pt');
        if (r.dataset.key === 'yaw') { yaw = Number(r.value); viewer?.setYaw(yaw); }
      };
      shell.props.onchange = ev => {
        const el = ev.target as HTMLInputElement | HTMLSelectElement;
        const key = el.dataset.key; if (!key || key === 'yaw') return;
        if (key === 'mood') return void pick({ mood: el.value });
        void look({ [key]: el instanceof HTMLInputElement && el.type === 'checkbox' ? el.checked : Number(el.value) });
      };
      shell.scene.onclick = ev => { const b = (ev.target as Element).closest<HTMLElement>('[data-outfit]'); if (b) void pick({ selected: b.dataset.outfit }); };
      shell.scene.ondblclick = ev => { const b = (ev.target as Element).closest<HTMLElement>('[data-outfit]'); if (b && shell.live().up) void send({ t: 'outfit', outfit: b.dataset.outfit, keep: true }); };
      shell.view.onclick = ev => { const b = (ev.target as Element).closest<HTMLElement>('[data-axis]'); if (b && viewer) viewer.view(b.dataset.axis as any, Number(b.dataset.sign)); };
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

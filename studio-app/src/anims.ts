// The Animations tab: clips.gd's slots and the Mixamo takes that play them (clip_sources.cfg), edited in
// the studio's copy in AppData (studio-core::anims in the backend). Save & reload tells her renderers to
// bake again; Add Mixamo FBX copies a take into anims/mixamo/<group>/ and imports it headless. The
// viewport previews the slot (or one take) on her 3D body with three.js.
import { convertFileSrc } from '@tauri-apps/api/core';
import { open } from '@tauri-apps/plugin-dialog';
import { escape, type Json, type Shell, type TabUi } from './tabs';
import { VrmViewer, type Take } from './viewer3d';

export function animsTab(shell: Shell): TabUi {
  let v: Json | null = null;
  let viewer: VrmViewer | null = null;
  let shown = '';
  let loadMs: number | null = null;

  const load = async () => { v = await shell.invoke('anims_view'); render(); };
  const call = async (cmd: string, args: Json = {}) => {
    try { v = await shell.invoke(cmd, args); render(); }
    catch (e) { shell.notify(String(e), true); }
  };

  /** The 3D preview: the slot's takes (or the one being previewed), from the edit (unsaved too). */
  async function preview() {
    if (!v) return;
    if (!v.vrm) {
      viewer?.dispose(); viewer = null; shown = 'none';
      shell.view.innerHTML = '<div class="note-center">The preview needs a 3D outfit (none in [overlay.outfits])</div>';
      return;
    }
    const takes: Take[] = (v.takes.takes as Json[]).filter(t => !v!.take || t.file === v!.take).map(t => ({ ...t, url: convertFileSrc(t.path) } as Take));
    const want = JSON.stringify([v.vrm, v.selected, takes, v.takes.loop, v.takes.vary]);
    if (want === shown) return;
    shown = want;
    if (!viewer) {
      shell.view.innerHTML = `<div class="render-host" id="vrm-host"></div><div class="note-center" id="vrm-note">Loading her 3D body…</div>`;
      viewer = new VrmViewer(shell.view.querySelector('#vrm-host')!);
    }
    const note = shell.view.querySelector<HTMLElement>('#vrm-note')!;
    const t0 = performance.now();
    try {
      await viewer.load(convertFileSrc(v.vrm));
      const failed = await viewer.play(takes, v.takes.loop, v.takes.vary);
      loadMs = Math.round(performance.now() - t0);
      note.hidden = !(takes.length === 0 || failed.length);
      note.classList.toggle('note-corner', failed.length > 0 && takes.length > failed.length);
      note.textContent = takes.length === 0 ? `${v.selected} has no takes: she plays its clip keyed in clips.gd on the desktop (rest pose here)`
        : takes.length === failed.length ? `None of the takes loaded: ${failed.join('; ')}` : `Skipped ${failed.map(f => f.split(':')[0]).join(', ')} (three.js can't read that FBX); the desktop still plays it`;
      renderMetrics();
    } catch (e) { note.hidden = false; note.textContent = `The 3D preview failed: ${String(e)}`; }
  }

  function renderMetrics() {
    if (!v) return;
    const slots = v.slots as Json[], groups = new Set((v.library as Json[]).map(l => l.group));
    shell.metrics([
      ['SLOTS', `${slots.filter(s => s.takes > 0).length} / ${slots.length}`, 'with Mixamo takes (the rest keyed)'],
      ['TAKES', String(v.library.length), `in anims/mixamo, ${groups.size} group${groups.size === 1 ? '' : 's'}`],
      ['PREVIEW', loadMs == null ? '—' : `${(loadMs / 1000).toFixed(1)} s`, 'load + retarget the takes'],
      ['IMPORT', v.importing ? '…' : v.import_ms == null ? '—' : `${(v.import_ms / 1000).toFixed(1)} s`, 'a new FBX, headless'],
    ]);
  }

  function render() {
    if (!v) return;
    const slot = v.selected, set = v.settings, files = v.files as string[];
    const n = files.length;
    shell.title(slot || 'Animations', !n ? 'keyed in clips.gd' : v.take ? `previewing ${v.take}` : `${n} take${n === 1 ? '' : 's'}, a random one each time · ${set.loop ? 'loops' : 'plays once'}`);
    void preview();
    shell.sceneTitle.textContent = 'Clip slots';
    shell.scene.innerHTML = `<div class="pane-section">${(v.slots as Json[]).map(s => `<button class="tree-row${s.name === slot ? ' selected' : ''}" data-slot="${escape(s.name)}"><span class="label">${escape(s.name)}</span><span class="meta">${s.takes ? `${s.takes} take${s.takes === 1 ? '' : 's'}` : 'keyed'}</span></button>`).join('') || '<p>Waiting for Raphael (her 3D outfit’s overlay3d)…</p>'}</div>`;
    const lib = (v.library as Json[]).filter(l => !files.includes(l.file));
    const groups = [...new Set(lib.map(l => l.group))];
    const missing = (f: string) => !(v!.library as Json[]).some(l => l.file === f);
    shell.props.innerHTML = slot ? `<div class="pane-section"><small>SLOT · ${escape(slot.toUpperCase())}</small>
      ${files.length ? files.map(f => `<div class="take-row"><button class="btn${v!.take === f ? ' checked' : ''}" data-take="${escape(f)}" title="Preview this take">▶</button><span class="take-name${missing(f) ? ' warn-text' : ''}" title="${missing(f) ? 'not in anims/mixamo: skipped' : escape(f)}">${escape(f)}</span><button class="btn" data-remove="${escape(f)}" title="Remove from this slot (the file stays)">remove</button></div>`).join('') : '<p class="note">No takes: she plays the clip keyed in clips.gd.</p>'}
      <div class="take-add"><select id="add-take"><option value="">Add a take…</option>${groups.map(g => `<optgroup label="${escape(g)}">${lib.filter(l => l.group === g).map(l => `<option value="${escape(l.file)}">${escape(l.file.split('/').pop())}</option>`).join('')}</optgroup>`).join('')}</select><button class="btn" data-action="anim-add">Add</button></div></div>
      <div class="pane-section"><small>PLAYBACK</small>
      <label class="check-row"><input type="checkbox" data-key="loop"${set.loop ? ' checked' : ''}> Loop</label>
      <label class="check-row"><input type="checkbox" data-key="vary"${set.vary ? ' checked' : ''}> A new take each loop</label>
      <label class="check-row"><input type="checkbox" data-key="keep_height"${set.keep_height ? ' checked' : ''}> Her hips at standing height</label>
      <div class="prop-row"><span>Start</span><input type="number" data-key="start" min="0" max="60" step="0.01" value="${set.start}"></div>
      <div class="prop-row"><span>End</span><input type="number" data-key="end" min="0" max="60" step="0.01" value="${set.end}" title="0 = to the end"></div>
      <div class="prop-row"><span>Lift</span><input type="number" data-key="lift" min="-1" max="1" step="0.005" value="${set.lift}" title="metres"></div>
      <div class="button-row"><button class="btn primary" data-action="anim-save"${v.dirty ? '' : ' disabled'}>Save &amp; reload</button><button class="btn" data-action="anim-revert"${v.dirty ? '' : ' disabled'}>Revert</button></div></div>
      <div class="pane-section"><small>NEW TAKE</small>
      <div class="prop-row"><label for="anim-group">Group</label><input id="anim-group" class="field-sm" value="${escape(v.group)}" placeholder="idle, talk, react, emotes, dance…"></div>
      <div class="button-row"><button class="btn" data-action="anim-fbx"${v.importing || !v.godot ? ' disabled' : ''}>${v.importing ? 'Importing…' : 'Add Mixamo FBX…'}</button></div>
      <p class="note">${v.from_user ? 'Editing your copy: %APPDATA%\\ChibiAgent\\clip_sources.cfg (a redeploy keeps it).' : 'Editing the shipped clip_sources.cfg: Save makes your own copy in %APPDATA%\\ChibiAgent.'}</p>
      ${v.note ? `<p class="note good">${escape(v.note)}</p>` : ''}</div>` : '';
    renderMetrics();
  }

  async function addFbx() {
    const path = await open({ filters: [{ name: 'Mixamo FBX', extensions: ['fbx'] }], multiple: false, title: 'Add a Mixamo take' });
    if (typeof path !== 'string') return;
    const group = shell.props.querySelector<HTMLInputElement>('#anim-group')?.value ?? '';
    await call('anims_add_fbx', { path, group });
    shell.status(v?.note ?? '');
  }

  return {
    async enter() {
      shown = ''; loadMs = null;
      shell.scene.onclick = ev => { const b = (ev.target as Element).closest<HTMLElement>('[data-slot]'); if (b) void call('anims_pick', { pick: { selected: b.dataset.slot } }); };
      shell.props.onclick = ev => {
        const t = ev.target as Element;
        const play = t.closest<HTMLElement>('[data-take]');
        if (play) return void call('anims_pick', { pick: { take: v?.take === play.dataset.take ? '' : play.dataset.take } });
        const rm = t.closest<HTMLElement>('[data-remove]');
        if (rm && v) return void call('anims_files', { files: (v.files as string[]).filter(f => f !== rm.dataset.remove) });
      };
      shell.props.onchange = ev => {
        const el = ev.target as HTMLInputElement;
        if (el.id === 'anim-group') return void call('anims_pick', { pick: { group: el.value } });
        const key = el.dataset.key; if (!key) return;
        void call('anims_set', { key, value: el.type === 'checkbox' ? el.checked : Number(el.value) });
      };
      await load();
    },
    leave() { viewer?.dispose(); viewer = null; shown = ''; shell.props.onclick = null; },
    hub(m) { if (['studio_character', 'outfit_state', 'anims'].includes(m.t)) void load(); },
    action(name) {
      switch (name) {
        case 'anim-add': {
          const pick = shell.props.querySelector<HTMLSelectElement>('#add-take')?.value;
          if (pick && v) void call('anims_files', { files: [...v.files, pick] });
          return true;
        }
        case 'anim-save': void call('anims_save').then(() => shell.status(v?.note ?? 'Saved')); return true;
        case 'anim-revert': void call('anims_revert'); return true;
        case 'anim-fbx': void addFbx(); return true;
        case 'anim-play': void call('anims_pick', { pick: { take: '' } }); return true;
        case 'anim-folder': void shell.invoke('anims_folder'); return true;
      }
      return false;
    },
  };
}

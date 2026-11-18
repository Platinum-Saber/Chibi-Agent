// The Wheel tab: the pose wheel's 8 slots (character.toml [wheel] slots, read by the overlay). A slot
// plays a built-in pose, a clips.gd slot or one Mixamo take (through a [Wheel<n>] section of the
// studio's clip_sources.cfg); on the 2D art a clip or take slot plays its fallback mood. Icons are her
// silhouette, rendered from the 3D body by Godot off-screen. The logic is studio-core::wheel.
import { convertFileSrc } from '@tauri-apps/api/core';
import { escape, range, type Json, type Shell, type TabUi } from './tabs';

const PERFORM: [string, string][] = [['wave', 'Wave'], ['cheer', 'Cheer'], ['think', 'Think'], ['look_around', 'Look around'], ['stretch', 'Stretch'], ['dance', 'Dance'], ['sit', 'Sit'], ['sleep', 'Sleep']];

export function wheelTab(shell: Shell): TabUi {
  let v: Json | null = null;

  const load = async () => { v = await shell.invoke('wheel_view'); render(); };
  const call = async (cmd: string, args: Json = {}) => {
    try { v = await shell.invoke(cmd, args); render(); }
    catch (e) { shell.notify(String(e), true); }
  };
  const set = (edit: Json) => call('wheel_set', { slot: v?.selected ?? 0, edit });

  /** The ring, clockwise from the top like the desktop wheel: a segment per slot with its icon. */
  function ring(): string {
    const W = 520, c = W / 2, ro = 210, ri = 104, gap = 1.6 * Math.PI / 180, span = Math.PI / 4;
    const pt = (r: number, a: number) => `${(c + r * Math.sin(a)).toFixed(1)},${(c - r * Math.cos(a)).toFixed(1)}`;
    const segs = (v!.slots as Json[]).map((s, i) => {
      const a0 = i * span - span / 2 + gap, a1 = i * span + span / 2 - gap, mid = i * span, rm = (ro + ri) / 2;
      const sel = i === v!.selected;
      const d = `M${pt(ro, a0)} A${ro},${ro} 0 0 1 ${pt(ro, a1)} L${pt(ri, a1)} A${ri},${ri} 0 0 0 ${pt(ri, a0)} Z`;
      const [ix, iy] = pt(rm, mid).split(',').map(Number);
      const size = (ro - ri) * (sel ? 0.62 : 0.56);
      const icon = s.icon_path ? `<image href="${convertFileSrc(s.icon_path)}?t=${s.icon_stamp ?? 0}" x="${ix - size / 2}" y="${iy - size / 2 - 8}" width="${size}" height="${size}" preserveAspectRatio="xMidYMid meet" opacity="${sel ? 1 : 0.86}"/>`
        : `<circle cx="${ix}" cy="${iy - 20}" r="6" fill="#ffffff70"/><rect x="${ix - 7}" y="${iy - 12}" width="14" height="18" rx="6" fill="#ffffff70"/>`;
      const [nx, ny] = pt(ro + 16, mid).split(',').map(Number);
      return `<g class="wheel-seg${sel ? ' selected' : ''}" data-slot="${i}"><path d="${d}"/>${icon}
        <text x="${ix}" y="${iy + size / 2 + 4}" text-anchor="middle" class="seg-label">${escape(s.label)}${s.changed ? ' •' : ''}</text>
        <text x="${nx}" y="${ny + 4}" text-anchor="middle" class="seg-num">${i + 1}</text></g>`;
    }).join('');
    const s = v!.slots[v!.selected];
    return `<svg class="wheel-svg" viewBox="0 0 ${W} ${W}" aria-label="The pose wheel">${segs}
      <text x="${c}" y="${c - 2}" text-anchor="middle" class="centre-label">${escape(s.label)}</text>
      <text x="${c}" y="${c + 18}" text-anchor="middle" class="centre-sub">${escape(s.plays)}</text></svg>`;
  }

  function render() {
    if (!v) return;
    const slots = v.slots as Json[], i = v.selected, s = slots[i];
    shell.title('Pose wheel', 'Right-click her opens it · clockwise from the top');
    shell.view.innerHTML = `<div class="wheel-view">${ring()}</div>`;
    shell.sceneTitle.textContent = 'Wheel slots';
    shell.scene.innerHTML = `<div class="pane-section">${slots.map((x, n) => `<button class="tree-row${n === i ? ' selected' : ''}" data-slot="${n}"><span class="stage-number">${n + 1}</span><span class="label">${escape(x.label)}${x.changed ? ' •' : ''}</span><span class="meta">${x.kind === 'perform' ? 'pose' : x.kind === 'clip' ? `clip ${escape(x.arg)}` : `take ${escape(String(x.arg).split('/').pop())}`}</span></button>`).join('')}</div>`;
    const choices: [string, string][] = s.kind === 'perform' ? PERFORM
      : s.kind === 'clip' ? (v.clip_slots as string[]).map(c => [c, c])
      : (v.takes as Json[]).map(t => [t.file, `${t.group} / ${String(t.file).split('/').pop()}`]);
    const opt = (vals: [string, string][], cur: string) => vals.map(([val, label]) => `<option value="${escape(val)}"${val === cur ? ' selected' : ''}>${escape(label)}</option>`).join('');
    shell.props.innerHTML = `<div class="pane-section"><small>SLOT ${i + 1} OF 8</small>
      <div class="prop-row"><label for="w-label">Label</label><input id="w-label" class="field-sm" maxlength="24" value="${escape(s.label)}"></div>
      <div class="prop-row"><span>Plays</span><span class="seg"><button class="btn${s.kind === 'perform' ? ' checked' : ''}" data-kind="perform">Pose</button><button class="btn${s.kind === 'clip' ? ' checked' : ''}" data-kind="clip">Clip slot</button><button class="btn${s.kind === 'take' ? ' checked' : ''}" data-kind="take">One take</button></span></div>
      <div class="prop-row"><span></span><select id="w-arg">${opt(choices, s.arg)}</select></div>
      ${s.kind !== 'perform' ? `<div class="prop-row"><span>Hold</span>${range('hold_s', s.hold_s ?? 8, 1, 60, 0.5, ' s')}</div>
      <div class="prop-row"><label for="w-fb">2D fallback</label><select id="w-fb"><option value="">happy (default)</option>${opt((v.moods as string[]).map(m => [m, m]), s.fallback_2d)}</select></div>
      <div class="prop-row"><span>Icon</span><span class="seg"><button class="btn" data-action="wheel-render"${v.rendering != null || !v.can_render ? ' disabled' : ''}>${v.rendering != null ? 'Rendering…' : 'Render from 3D body'}</button>${s.icon ? '<button class="btn" data-action="wheel-default-icon">default</button>' : ''}</span></div>` : ''}
      <div class="button-row"><button class="btn primary" data-action="wheel-apply"${v.dirty && shell.live().up ? '' : ' disabled'}>Apply wheel</button><button class="btn" data-action="wheel-revert"${v.dirty ? '' : ' disabled'}>Revert</button><button class="btn" data-action="wheel-reset">Reset all 8</button></div>
      <p class="note">Apply saves the slots in her character.toml; a take slot also gets a [Wheel&lt;n&gt;] section in your clip_sources.cfg. On the 2D art a clip or take slot plays its fallback mood.</p>
      ${v.note ? `<p class="note good">${escape(v.note)}</p>` : ''}</div>`;
    const count = (k: string) => slots.filter(x => x.kind === k).length;
    shell.metrics([
      ['SLOTS', '8 / 8', 'fixed ring, clockwise from the top'],
      ['POSES', String(count('perform')), `${count('clip')} clip slot(s), ${count('take')} take(s)`],
      ['ICONS', String(slots.filter(x => x.icon).length), v.render_ms ? `rendered, the last in ${(v.render_ms / 1000).toFixed(1)} s` : 'rendered from her 3D body'],
      ['CHANGED', String(slots.filter(x => x.changed).length), v.dirty ? 'Apply to use them' : 'as Raphael has it'],
    ]);
  }

  return {
    async enter() {
      const pick = (ev: Event) => { const g = (ev.target as Element).closest<HTMLElement>('[data-slot]'); if (g) void call('wheel_pick', { slot: Number(g.dataset.slot) }); };
      shell.view.onclick = pick; shell.scene.onclick = pick;
      shell.props.onclick = ev => {
        const b = (ev.target as Element).closest<HTMLElement>('[data-kind]');
        if (!b || !v) return;
        const k = b.dataset.kind!, s = v.slots[v.selected];
        if (k === s.kind) return;
        const first = k === 'perform' ? 'wave' : k === 'clip' ? (v.clip_slots[0] ?? 'Happy') : (v.takes[0]?.file ?? '');
        if (first) void set({ plays: `${k}:${first}` });
      };
      shell.props.oninput = ev => { const r = ev.target as HTMLInputElement; if (r.type === 'range') { const o = r.parentElement?.querySelector('output'); if (o) o.textContent = `${r.value} s`; } };
      shell.props.onchange = ev => {
        const el = ev.target as HTMLInputElement | HTMLSelectElement;
        if (!v) return;
        const s = v.slots[v.selected];
        if (el.id === 'w-label') void set({ label: el.value });
        else if (el.id === 'w-arg') void set({ plays: `${s.kind}:${el.value}` });
        else if (el.id === 'w-fb') void set({ fallback_2d: el.value });
        else if (el.dataset.key === 'hold_s') void set({ hold_s: Number(el.value) });
      };
      await load();
    },
    leave() { shell.props.onclick = null; shell.view.onclick = null; },
    hub(m) { if (['character_state', 'studio_character', 'wheel'].includes(m.t)) void load(); },
    action(name) {
      switch (name) {
        case 'wheel-apply': void call('wheel_apply').then(() => shell.status(v?.note ?? '')); return true;
        case 'wheel-revert': void call('wheel_reset', { to: 'revert' }); return true;
        case 'wheel-reset': void call('wheel_reset', { to: 'reset' }).then(() => shell.status('The built-in eight: Apply to use them')); return true;
        case 'wheel-render': void call('wheel_render', { slot: v?.selected ?? 0 }); return true;
        case 'wheel-default-icon': void set({ icon: '' }); return true;
      }
      return false;
    },
  };
}

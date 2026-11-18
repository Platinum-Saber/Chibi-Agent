// The Voice tab: her engine, voice, speed and NFE (voice_tune) and test lines (voice_test) with the
// agent's timings. The logic is studio-core::voice in the backend; this renders its view().
import { busy, escape, ms, range, type Json, type Shell, type TabUi } from './tabs';

export function voiceTab(shell: Shell): TabUi {
  let v: Json | null = null;
  let line = 'Understood, Sir. The report is ready.';

  const load = async (force = true) => { v = await shell.invoke('voice_view'); render(force); };
  const edit = async (patch: Json) => { if (!v) return; v = await shell.invoke('voice_edit', { edit: { ...v.edit, ...patch } }); render(true); };
  const run = async (cmd: string, args: Json = {}) => {
    try { v = await shell.invoke(cmd, args); render(true); }
    catch (e) { shell.notify(String(e), true); }
  };

  function render(force: boolean) {
    if (!v) return;
    const e = v.edit, cur = v.current, kokoro = e.engine === 'kokoro';
    const cfg = v.config;
    shell.title('Voice', `In use: ${cur.label} · speed ${Number(cur.speed).toFixed(2)}${cur.engine === 'kokoro' ? '' : ` · NFE ${cur.nfe}`}`);
    // the viewport: the line to say and the test history
    // built once per visit (the line being typed stays); the note and history update in place
    if (!shell.view.querySelector('#voice-list')) {
      shell.view.innerHTML = `<div class="doc-view">
        <div class="say-row"><input id="voice-line" class="field" maxlength="300" value="${escape(line)}" aria-label="A line for her to say"><button class="btn primary" data-action="voice-say">Say</button></div>
        <p class="note" id="voice-note"></p><div id="voice-list"></div></div>`;
    }
    const can = shell.live().up && shell.live().last['studio_status']?.clients?.includes('voice');
    shell.view.querySelector<HTMLButtonElement>('[data-action=voice-say]')!.disabled = !can;
    shell.view.querySelector('#voice-note')!.textContent = can ? 'She says it with the voice on the right (changes are applied first). Timings come from the agent: first audio and the whole line.'
      : shell.live().up ? 'Her voice process isn’t connected.' : `Not connected: ${shell.live().why}`;
    const rows = (v.history as Json[]).map(t => `<tr><td>${escape(t.text)}</td><td>${escape(t.tune)}</td><td>${t.first_ms == null ? (t.cancelled ? 'cancelled' : '…') : ms(t.first_ms)}</td><td>${t.cancelled ? 'cancelled' : ms(t.total_ms)}</td></tr>`).join('');
    shell.view.querySelector('#voice-list')!.innerHTML = rows ? `<table><thead><tr><th>Line</th><th>Voice</th><th>First audio</th><th>Whole line</th></tr></thead><tbody>${rows}</tbody></table>` : '<p class="empty">No test lines yet.</p>';
    // Scene: the engine's voices
    shell.sceneTitle.textContent = kokoro ? 'Kokoro voices' : 'F5 reference clips';
    let last = '';
    shell.scene.innerHTML = `<div class="pane-section">${kokoro
      ? (v.kokoro as Json[]).map(k => `${k.group !== last ? `<div class="group-label">${escape((last = k.group).toUpperCase())}</div>` : ''}<button class="tree-row${k.id === e.voice ? ' selected' : ''}" data-voice="${escape(k.id)}"><span class="label">${escape(k.id)}</span>${cur.engine === 'kokoro' && cur.voice === k.id ? '<span class="meta">in use</span>' : ''}</button>`).join('') || '<p>No Kokoro voices found (voices-v1.0.bin).</p>'
      : `<button class="tree-row${e.voice === '' ? ' selected' : ''}" data-voice=""><span class="label">config.toml’s reference</span></button>` + (v.refs as Json[]).map(r => `<button class="tree-row${r.path === e.voice ? ' selected' : ''}" data-voice="${escape(r.path)}"><span class="label">${escape(r.name)}</span><span class="meta">${r.transcript ? '' : 'no transcript'}</span></button>`).join('')}</div>`;
    // Properties
    if (force || !busy(shell.props)) {
      shell.props.innerHTML = `<div class="pane-section"><small>VOICE</small>
        <div class="prop-row"><span>Engine</span><span class="seg"><button class="btn${!kokoro ? ' checked' : ''}" data-action="voice-engine" data-engine="f5">F5 clone</button><button class="btn${kokoro ? ' checked' : ''}" data-action="voice-engine" data-engine="kokoro">Kokoro</button></span></div>
        <div class="prop-row"><span>Voice</span><span class="prop-value">${escape(e.label)}</span></div>
        <div class="prop-row"><span>Speed</span>${range('speed', e.speed, 0.5, 1.6, 0.05, '×')}</div>
        <div class="prop-row"><span>NFE</span>${range('nfe', e.nfe, 4, 32, 1, '', kokoro)}</div>
        <div class="button-row"><button class="btn primary" data-action="voice-apply"${v.dirty ? '' : ' disabled'}>Apply voice</button><button class="btn" data-action="voice-reset">Use config.toml’s voice</button></div>
        <p class="note${v.dirty ? ' warn' : ''}">${v.dirty ? 'Changed here, not applied yet (Say applies it first).' : 'This is the voice she uses.'} Applied voices are kept in her character.toml.</p></div>
        <div class="pane-section"><small>F5 RUNTIME</small>
        <div class="prop-row"><span>Engine</span><span class="prop-value">${escape(cfg?.f5_engine ?? '—')}</span></div>
        <div class="prop-row"><span>EP</span><span class="prop-value">${escape(cfg?.f5_onnx_ep ?? '—')}</span></div>
        <div class="prop-row"><span>Speech in</span><span class="prop-value">${escape(cfg?.stt_model ?? '—')}</span></div></div>`;
    }
    const lastTest = (v.history as Json[]).find(t => t.first_ms != null);
    shell.metrics([
      ['ENGINE', kokoro ? 'Kokoro' : 'F5', kokoro ? 'CPU preset voices' : `${cfg?.f5_engine === 'onnx' ? 'TensorRT' : cfg?.f5_engine ?? ''} worker`],
      ['SPEED', `${Number(e.speed).toFixed(2)}×`, v.dirty ? 'changes not applied' : 'in use'],
      ['NFE', kokoro ? '—' : String(e.nfe), kokoro ? 'F5 only' : 'flow steps a sentence'],
      ['LAST TEST', lastTest ? ms(lastTest.first_ms) : '—', lastTest ? 'to first audio' : 'say a line to measure'],
    ]);
  }

  // live slider values, and send on release
  const onInput = (ev: Event) => {
    const r = ev.target as HTMLInputElement;
    if (r.type === 'range') { const o = r.parentElement?.querySelector('output'); if (o) o.textContent = r.value + (r.dataset.key === 'speed' ? '×' : ''); }
  };
  const onChange = (ev: Event) => {
    const r = ev.target as HTMLInputElement;
    if (r.type === 'range' && r.dataset.key) void edit({ [r.dataset.key]: Number(r.value) });
  };
  const onKey = (ev: KeyboardEvent) => { if ((ev.target as HTMLElement).id === 'voice-line' && ev.key === 'Enter') void say(); };
  const say = async () => {
    line = shell.view.querySelector<HTMLInputElement>('#voice-line')?.value ?? line;
    await run('voice_say', { line });
    shell.status('Sent to Raphael: her voice says it');
  };

  return {
    async enter() {
      shell.props.oninput = onInput; shell.props.onchange = onChange; shell.view.onkeydown = onKey;
      shell.scene.onclick = ev => { const b = (ev.target as Element).closest<HTMLElement>('[data-voice]'); if (b) void edit({ voice: b.dataset.voice }); };
      await load();
    },
    hub(m) { if (['studio_voice', 'speak_timing', 'studio_status'].includes(m.t)) void load(false); },
    action(name, el) {
      switch (name) {
        case 'voice-say': void say(); return true;
        case 'voice-engine': {
          const k = el.dataset.engine === 'kokoro';
          void edit({ engine: el.dataset.engine, voice: k ? (v?.kokoro?.find((x: Json) => x.id === 'bf_emma')?.id ?? v?.kokoro?.[0]?.id ?? 'bf_emma') : '', speed: k ? 1.0 : (v?.config?.speed ?? 0.9) });
          return true;
        }
        case 'voice-apply': void run('voice_apply').then(() => shell.status('Voice applied: she uses it from her next line')); return true;
        case 'voice-reset': void run('voice_reset'); return true;
        case 'voice-clear': void run('voice_clear'); return true;
        case 'voice-replay': { const t = v?.history?.[0]; if (t) { line = t.text; void say(); } return true; }
      }
      return false;
    },
  };
}

// The Agent tab: her chat model, sampling, keep-alive and tool selection (config_set, written into
// Saber's config.toml by the agent), and test turns (text_input) with the streamed reply and tool pick.
// The logic is studio-core::agent in the backend; this renders its view().
import { busy, escape, ms, range, type Json, type Shell, type TabUi } from './tabs';

const KEEP = ['30s', '60s', '120s', '5m', '10m', '30m', '-1'];
const CTX = [4096, 8192, 16384, 32768];

export function agentTab(shell: Shell): TabUi {
  let v: Json | null = null;

  const load = async (force = true) => { v = await shell.invoke('agent_view'); render(force); };
  const edit = async (patch: Json) => {
    try { v = await shell.invoke('agent_edit', { edit: patch }); render(true); }
    catch (e) { shell.notify(String(e), true); }
  };

  function render(force: boolean) {
    if (!v) return;
    const e = v.edit, g = v.got;
    shell.title('Agent', g ? `${g.model} · temperature ${g.temperature} · keep alive ${g.keep_alive}` : 'Waiting for Raphael’s settings…');
    if (!shell.view.querySelector('#agent-list')) {
      shell.view.innerHTML = `<div class="doc-view">
        <div class="say-row"><input id="agent-line" class="field" maxlength="2000" placeholder="A test turn, as typed in her panel" aria-label="Test turn"><button class="btn primary" data-action="agent-send">Send</button></div>
        <p class="note">A real turn: tools still ask on her panel before acting. Her reply streams here and on her panel.</p><div id="agent-list" class="doc-list"></div></div>`;
    }
    shell.view.querySelector<HTMLButtonElement>('[data-action=agent-send]')!.disabled = !shell.live().up;
    const turns = (v.turns as Json[]).slice().reverse().map(t => `<div class="turn"><span class="asked">${escape(t.asked)}</span><span class="reply">${escape(t.reply) || '…'}</span>
      <span class="meta">${t.picked ? `tools: ${escape(t.picked)} · ` : ''}first words ${ms(t.first_ms)} · done ${ms(t.done_ms)}</span></div>`).join('');
    shell.view.querySelector('#agent-list')!.innerHTML = turns || '<p class="empty">No test turns yet.</p>';
    // Scene: the tool families, lit by the last pick ("name score, name score" or "all …")
    const pick = String(v.last_pick ?? '');
    const scores = new Map(pick.split(', ').map(p => p.split(' ')).filter(p => p.length === 2).map(([n, s]) => [n, s] as [string, string]));
    shell.sceneTitle.textContent = 'Tool families';
    shell.scene.innerHTML = `<div class="pane-section">${(v.family_names as string[]).map(n => `<div class="tree-row${scores.has(n) ? ' lit' : ''}"><span class="label">${escape(n)}</span><span class="meta">${escape(scores.get(n) ?? '')}</span></div>`).join('') || '<p>Waiting for Raphael…</p>'}
      ${pick.startsWith('all') ? `<p class="note">Last turn: ${escape(pick)}</p>` : ''}</div>`;
    if (e && (force || !busy(shell.props))) {
      const opt = (vals: (string | number)[], cur: string | number, label = (x: string | number) => String(x)) => vals.map(x => `<option value="${x}"${String(x) === String(cur) ? ' selected' : ''}>${escape(label(x))}</option>`).join('');
      const models = (v.models as string[]).includes(e.model) ? v.models : [e.model, ...v.models];
      shell.props.innerHTML = `<div class="pane-section"><small>MODEL</small>
        <div class="prop-row"><label for="a-model">Chat model</label><select id="a-model" data-key="model">${opt(models, e.model)}</select></div>
        <div class="prop-row"><span>Temperature</span>${range('temperature', e.temperature, 0, 1.5, 0.05)}</div>
        <div class="prop-row"><label for="a-ctx">Context</label><select id="a-ctx" data-key="num_ctx" data-num="1">${opt(CTX, e.num_ctx, x => `${x} tokens`)}</select></div>
        <div class="prop-row"><label for="a-keep">Keep alive</label><select id="a-keep" data-key="keep_alive">${opt(KEEP, e.keep_alive, x => x === '-1' ? 'forever (-1)' : String(x))}</select></div>
        <div class="prop-row"><span>Vision</span><span class="prop-value">${escape(e.vision_model)} (config.toml; restart)</span></div></div>
        <div class="pane-section"><small>TOOL SELECTION</small>
        <label class="check-row"><input type="checkbox" data-key="select"${e.select ? ' checked' : ''}> Send only the likely families</label>
        <div class="prop-row"><span>Families</span>${range('families', e.families, 1, 14, 1, '', !e.select)}</div>
        <div class="prop-row"><span>Margin</span>${range('margin', e.margin, 0, 0.2, 0.005, '', !e.select)}</div>
        <div class="prop-row"><span>Min sim</span>${range('min_sim', e.min_sim, 0, 1, 0.01, '', !e.select)}</div>
        <div class="prop-row"><span>Sticky turns</span>${range('sticky_turns', e.sticky_turns, 0, 6, 1, '', !e.select)}</div>
        <label class="check-row"><input type="checkbox" data-key="quick_replies"${e.quick_replies ? ' checked' : ''}> A simple tool answers itself</label>
        <label class="check-row"><input type="checkbox" data-key="log_content"${e.log_content ? ' checked' : ''}> Full text in agent.log (debug)</label>
        <p class="note">Each change goes into your %APPDATA%\\ChibiAgent\\config.toml (the shipped one stays) and applies from her next request.</p>
        ${v.note ? `<p class="note good">${escape(v.note)}</p>` : ''}</div>`;
    }
    const last = (v.turns as Json[]).slice().reverse().find(t => t.first_ms != null);
    shell.metrics(g ? [
      ['MODEL', String(g.model).split(':')[1]?.toUpperCase() ?? g.model, g.model],
      ['TEMPERATURE', Number(g.temperature).toFixed(2), 'lower: steadier tool choice'],
      ['KEEP ALIVE', g.keep_alive, 'then Ollama unloads her'],
      last ? ['LAST TURN', ms(last.first_ms), 'to first words'] : ['TOOLS SENT', g.select ? String(g.families) : 'all', g.select ? `families a turn (of ${v.family_names.length})` : 'selection off'],
    ] : [['MODEL', '—', 'waiting for Raphael'], ['TEMPERATURE', '—', ''], ['KEEP ALIVE', '—', ''], ['LAST TURN', '—', '']]);
  }

  const send = async () => {
    const input = shell.view.querySelector<HTMLInputElement>('#agent-line');
    const line = input?.value.trim() ?? '';
    if (!line) return;
    try { v = await shell.invoke('agent_turn', { line }); if (input) input.value = ''; render(true); shell.status('Sent to Raphael: her reply streams in here and on her panel'); }
    catch (e) { shell.notify(String(e), true); }
  };

  return {
    async enter() {
      shell.props.oninput = ev => {
        const r = ev.target as HTMLInputElement;
        if (r.type === 'range') { const o = r.parentElement?.querySelector('output'); if (o) o.textContent = r.value; }
      };
      shell.props.onchange = ev => {
        const el = ev.target as HTMLInputElement | HTMLSelectElement;
        const key = el.dataset.key; if (!key) return;
        const value = el instanceof HTMLInputElement && el.type === 'checkbox' ? el.checked
          : el instanceof HTMLInputElement && el.type === 'range' ? Number(el.value)
          : el.dataset.num ? Number(el.value) : el.value;
        void edit({ [key]: value });
      };
      shell.view.onkeydown = ev => { if ((ev.target as HTMLElement).id === 'agent-line' && ev.key === 'Enter') void send(); };
      shell.scene.onclick = null;
      await load();
    },
    hub(m) { if (['studio_agent', 'config_state', 'bubble', 'turn_tools', 'studio_status'].includes(m.t)) void load(false); },
    action(name) {
      if (name === 'agent-send') { void send(); return true; }
      if (name === 'agent-refresh') { shell.status('The model list is read when the studio connects: reload the studio to refresh it'); return true; }
      return false;
    },
  };
}

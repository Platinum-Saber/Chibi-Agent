// The Server tab: a home server that does her thinking (`[ollama.remote]`). The form, a test of it and
// the setup steps with the form's address filled in. The agent checks, tests and saves (agent-rs/src/server.rs);
// saved settings apply when she restarts.
import { busy, escape, type Json, type Shell, type TabUi } from './tabs';

const ROLES: Record<string, string> = { chat: 'Chat', memory: 'Memory', 'screen reading': 'Screen reading' };

export function serverTab(shell: Shell): TabUi {
  let form: Json | null = null;   // the settings being edited (kept while other tabs are open)
  let base = '';                  // the saved settings the form started from
  let result: Json | null = null; // the last test or save
  let waiting = '';               // 'test' | 'save' | 'restart'
  let more = false;
  let timer: ReturnType<typeof setTimeout>;

  const facts = () => shell.live().last['studio_server'] as Json | undefined;
  const changed = () => !!form && JSON.stringify(form) !== base;
  const take = (force = false) => {
    const f = facts(); if (!f) return;
    const saved = JSON.stringify(f.server);
    if (!form || force || (saved !== base && !changed())) { form = JSON.parse(saved); base = saved; }
  };

  function steps() {
    const f = form!, host = f.hosts[0] || 'homeserver', at = `${f.user ? `${f.user}@` : ''}${host}`;
    const script = facts()?.script ?? 'packaging\\homeserver\\setup.sh';
    const cmd = (c: string) => `<div class="cmd"><code>${escape(c)}</code><button class="btn" data-action="server-copy" data-copy="${escape(c)}">Copy</button></div>`;
    if (f.connect === 'direct') return `<ol class="steps">
      <li><strong>Install Ollama on the other computer</strong><span>Any Windows, Mac or Linux PC works. Let it accept connections from your network: set the environment variable OLLAMA_HOST to 0.0.0.0, then restart Ollama.</span></li>
      <li><strong>Give it her models</strong><span>Run these there. Her chat model is made from qwen3.5:4b; the guide (docs\\home-server.md) has the commands.</span>${cmd('ollama pull qwen3.5:4b')}${cmd('ollama pull nomic-embed-text')}</li>
      <li><strong>Fill in its address and press Test connection</strong></li></ol>
      <p class="note">Direct has no password or encryption: anyone on your network can use that Ollama and could read what you say to her. Use it only on a network you trust, and never open the port to the internet.</p>`;
    return `<ol class="steps">
      <li><strong>Get a Linux computer with SSH</strong><span>Ubuntu with an NVIDIA card of 4 GB or more is a good fit. Fill in its address and your user name there.</span></li>
      <li><strong>Let this PC sign in with a key</strong><span>In PowerShell. Skip the first line if you already have a key. Leave the passphrase empty, or use ssh-agent: she can't type one.</span>${cmd('ssh-keygen -t ed25519')}${cmd(`Get-Content "$env:USERPROFILE\\.ssh\\id_ed25519.pub" | ssh ${at} "mkdir -p ~/.ssh && cat >> ~/.ssh/authorized_keys && chmod 700 ~/.ssh && chmod 600 ~/.ssh/authorized_keys"`)}</li>
      <li><strong>Set the server up</strong><span>Installs Ollama in your home folder there and downloads her models (about 4 GB).</span>${cmd(`scp "${script}" ${at}:raphael-setup.sh`)}${cmd(`ssh ${at} "bash raphael-setup.sh"`)}</li>
      <li><strong>Press Test connection, then Save and restart</strong></li></ol>`;
  }

  function resultHtml() {
    if (waiting) return `<div class="turn" role="status"><span class="asked">${{ test: 'Testing… up to 15 seconds for each address', save: 'Saving…', restart: 'Raphael is restarting…' }[waiting]}</span></div>`;
    if (!result) return '';
    const models = (result.models as Json[] | undefined ?? []).map(m => `<span class="meta">${ROLES[m.for] ?? escape(m.for)}: ${escape(m.name)} · ${m.there ? 'there' : 'not there yet'}</span>`).join('');
    const good = result.ok && result.ready !== false;
    return `<div class="turn ${good ? 'good' : 'bad'}" role="status"><span class="asked">${escape(result.message)}</span>${models}</div>`;
  }

  function render(force: boolean) {
    take();
    const f = form, s = (shell.live().last['studio_status'] ?? {}) as Json;
    if (!f) {
      shell.title('Server', shell.live().up ? 'Update Raphael to use a home server' : 'Waiting for Raphael…');
      shell.view.innerHTML = ''; shell.props.innerHTML = ''; shell.scene.innerHTML = ''; shell.metrics([]);
      return;
    }
    const srv = s.server as Json | null | undefined, on = srv?.up;
    const where = !srv ? 'This PC does her thinking' : on ? 'Your home server does her thinking' : 'Your home server isn’t answering, so this PC does her thinking';
    shell.title('Server', where);
    if (!shell.view.querySelector('#server-steps')) shell.view.innerHTML = `<div class="doc-view"><div id="server-result"></div>
      <p class="note">A home server is another computer that runs her chat model, so this one keeps its memory free. When it's off, this PC answers as before.</p><div id="server-steps"></div></div>`;
    // only what changed: a status comes every 5 s and mustn't drop a selection being copied
    const put = (id: string, html: string) => { const el = shell.view.querySelector<HTMLElement>(id)!; if (el.dataset.html !== html) { el.dataset.html = html; el.innerHTML = html; } };
    put('#server-result', resultHtml()); put('#server-steps', steps());

    shell.sceneTitle.textContent = 'Where each part runs';
    const row = (name: string, there: boolean) => `<div class="tree-row${there ? ' lit' : ''}"><span class="label">${name}</span><span class="meta">${there ? 'home server' : 'this PC'}</span></div>`;
    shell.scene.innerHTML = `<div class="pane-section">${row('Chat', !!srv?.chat)}${row('Memory', !!srv?.embed)}${row('Screen reading', !!srv?.vision)}${row('Voice', false)}</div>`;

    const restart = facts()?.restart && !changed();
    if (force || !busy(shell.props)) {
      const direct = f.connect === 'direct';
      shell.props.innerHTML = `<div class="pane-section"><small>HOME SERVER</small>
        <label class="check-row"><input type="checkbox" data-key="enabled"${f.enabled ? ' checked' : ''}> Use a home server</label>
        <div class="prop-row"><label for="s-connect">Connect by</label><select id="s-connect" data-key="connect"><option value="ssh"${direct ? '' : ' selected'}>SSH tunnel (recommended)</option><option value="direct"${direct ? ' selected' : ''}>Direct, no encryption</option></select></div>
        <div class="prop-row"><label for="s-host">Address</label><input id="s-host" class="field-sm" data-key="host0" spellcheck="false" placeholder="homeserver or 192.168.0.20" value="${escape(f.hosts[0] ?? '')}"></div>
        ${direct ? '' : `<div class="prop-row"><label for="s-host2">Second address</label><input id="s-host2" class="field-sm" data-key="host1" spellcheck="false" placeholder="optional, tried next" value="${escape(f.hosts.slice(1).join(', '))}"></div>
        <div class="prop-row"><label for="s-user">User name</label><input id="s-user" class="field-sm" data-key="user" spellcheck="false" autocomplete="off" placeholder="your name on the server" value="${escape(f.user)}"></div>`}
        <div class="prop-row"><label for="s-port">Ollama port</label><input id="s-port" type="number" min="1" max="65535" data-key="remote_port" value="${escape(f.remote_port)}"></div></div>
        <div class="pane-section"><small>WHAT RUNS THERE</small>
        <label class="check-row"><input type="checkbox" checked disabled> Chat</label>
        <label class="check-row"><input type="checkbox" data-key="embed"${f.embed ? ' checked' : ''}> Memory search</label>
        <label class="check-row"><input type="checkbox" data-key="vision_on"${f.vision_on === 'remote' ? ' checked' : ''}> Screen reading (needs 8 GB or more there)</label></div>
        ${direct ? '' : `<details class="pane-section"${more ? ' open' : ''}><summary>More</summary><div class="prop-row"><label for="s-alias">Host key name</label><input id="s-alias" class="field-sm" data-key="host_key_alias" spellcheck="false" placeholder="only for two addresses" value="${escape(f.host_key_alias)}"></div>
        <p class="note">With two addresses for one server, the name its key is saved under on this PC.</p></details>`}
        <div class="button-row"><button class="btn" data-action="server-test">Test connection</button><button class="btn wear" data-action="server-save">Save</button><button class="btn wear" data-action="server-restart">Restart Raphael</button></div>
        <p class="note" id="server-note"></p>`;
    }
    const button = (a: string) => shell.props.querySelector<HTMLButtonElement>(`[data-action=${a}]`)!;
    const idle = shell.live().up && !waiting;
    button('server-test').disabled = !idle;
    button('server-save').disabled = !idle || !changed(); button('server-save').hidden = !!restart;
    button('server-restart').disabled = !idle; button('server-restart').hidden = !restart;
    shell.props.querySelector('#server-note')!.textContent = restart ? 'Saved. It applies when Raphael restarts (a few seconds).' : changed() ? 'Not saved yet.' : '';
    shell.metrics([]);
  }

  const wait = (what: string, seconds: number, late: string) => {
    waiting = what; result = null; clearTimeout(timer);
    timer = setTimeout(() => { waiting = ''; result = { ok: false, message: late }; render(false); }, seconds * 1000);
    render(true);
  };
  const ask = async (t: string, what: string, seconds: number) => {
    wait(what, seconds, 'Raphael didn’t answer. Try again.');
    try { await shell.invoke('send', { msg: { t, server: form } }); }
    catch (e) { clearTimeout(timer); waiting = ''; result = { ok: false, message: String(e) }; render(true); }
  };

  return {
    async enter() {
      // typed text counts at once, so Save lights up without leaving the field
      const edit = (ev: Event) => {
        const el = ev.target as HTMLInputElement | HTMLSelectElement, key = el.dataset.key;
        if (!form || !key) return;
        const text = el.value.trim();
        if (key === 'host0') form.hosts = [text, ...form.hosts.slice(1)];
        else if (key === 'host1') form.hosts = [form.hosts[0] ?? '', ...text.split(/[,\s]+/)];
        else if (key === 'remote_port') form.remote_port = Number(text);
        else if (key === 'vision_on') form.vision_on = (el as HTMLInputElement).checked ? 'remote' : 'local';
        else if (key === 'connect') {
          form.connect = text;
          // each way's usual port, unless another was chosen; direct takes one address
          if (form.remote_port === (text === 'direct' ? 11435 : 11434)) form.remote_port = text === 'direct' ? 11434 : 11435;
          if (text === 'direct') form.hosts = form.hosts.slice(0, 1);
        } else if (el instanceof HTMLInputElement && el.type === 'checkbox') form[key] = el.checked;
        else form[key] = text;
        while (form.hosts.length && !form.hosts[form.hosts.length - 1]) form.hosts.pop();
        result = null;
        render(key === 'connect');
      };
      shell.props.oninput = edit;
      shell.props.onclick = ev => { if ((ev.target as HTMLElement).closest('summary')) more = !more; };
      render(true);
    },
    hub(m) {
      if (m.t === 'server_state') {
        clearTimeout(timer); waiting = '';
        result = m.what === 'save' && m.ok ? null : m;
      } else if (m.t === 'studio_server') {
        if (waiting === 'restart' && !m.restart) { clearTimeout(timer); waiting = ''; result = { ok: true, message: 'Raphael is back with your settings.' }; }
        if (waiting === 'save') take(true);
      } else if (m.t !== 'studio_status') return;
      render(m.t !== 'studio_status');
    },
    action(name, el) {
      if (name === 'server-test') { void ask('server_test', 'test', 75); return true; }
      if (name === 'server-save') { void ask('server_set', 'save', 10); return true; }
      if (name === 'server-restart') {
        wait('restart', 60, 'Raphael hasn’t come back yet. Start her from the Start menu if she stays away.');
        void shell.invoke('send', { msg: { t: 'command', name: 'restart' } }).catch(e => shell.notify(String(e), true));
        return true;
      }
      if (name === 'server-copy') {
        void navigator.clipboard.writeText(el.dataset.copy ?? '').then(() => shell.notify('Copied'), () => shell.notify('Couldn’t copy: select the line and press Ctrl+C', true));
        return true;
      }
      return false;
    },
  };
}

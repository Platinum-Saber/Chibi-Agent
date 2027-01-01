// The Vision tab: the webcam as raphael-vision sees it, and what it recognises. The picture (`vfr`,
// a small JPEG) and the hand states (`vis`, every frame) come from the agent only while this tab
// is shown (vision_watch); it draws the recognition steps over the picture: palm detections (red),
// the rotated crops the landmark model reads (yellow), the 21-point skeletons (green), the pinch
// (thumb–index line) and the hand cursor. Recording samples and training run in raphael-vision.
import { escape, type Json, type Shell, type TabUi } from './tabs';

const BONES: [number, number][] = [[0, 1], [1, 2], [2, 3], [3, 4], [0, 5], [5, 6], [6, 7], [7, 8], [5, 9], [9, 10], [10, 11], [11, 12],
  [9, 13], [13, 14], [14, 15], [15, 16], [13, 17], [0, 17], [17, 18], [18, 19], [19, 20]];

export function visionTab(shell: Shell): TabUi {
  let state: Json | null = null;   // vision_state: {vision: {wanted, running, paused_for_game, built, ready, camera, cameras}, bindings}
  let vis: Json | null = null;     // the last vis
  let status = '';                 // recording / training / error line
  let trained: Json | null = null;
  const log: string[] = [];        // recent events and actions
  const img = new Image();
  let imgReady = false;
  let drawQueued = false;
  let lastPropsKey = '';

  const send = async (m: Json) => {
    try { await shell.invoke('send', { msg: m }); }
    catch (e) { shell.notify(String(e), true); }
  };

  img.onload = () => { imgReady = true; queueDraw(); };

  function queueDraw() {
    if (drawQueued) return;
    drawQueued = true;
    requestAnimationFrame(() => { drawQueued = false; draw(); });
  }

  function draw() {
    const c = shell.view.querySelector<HTMLCanvasElement>('#vision-canvas');
    if (!c) return;
    const g = c.getContext('2d')!;
    const W = c.width, H = c.height;
    g.fillStyle = '#101418';
    g.fillRect(0, 0, W, H);
    if (imgReady) g.drawImage(img, 0, 0, W, H);
    else {
      g.fillStyle = '#8899aa';
      g.font = '15px system-ui';
      g.textAlign = 'center';
      const v = state?.vision;
      g.fillText(!v ? 'Waiting for Raphael…' : !v.built ? 'raphael-vision isn’t built (bin\\raphael-vision.exe)'
        : v.paused_for_game ? 'Paused: gaming mode' : !v.wanted ? 'The camera is off' : 'Starting the camera…', W / 2, H / 2);
    }
    if (!vis) return;
    const P = (p: number[]) => [p[0] * W, p[1] * H];
    g.lineWidth = 2;
    // 1. palm detections (only on frames the palm model ran)
    g.strokeStyle = 'rgba(255,70,70,0.9)';
    for (const b of (vis.palms ?? []) as number[][]) g.strokeRect(b[0] * W, b[1] * H, (b[2] - b[0]) * W, (b[3] - b[1]) * H);
    // 2. crops and 3. skeletons
    const states = new Map(((vis.hands ?? []) as Json[]).map(h => [h.id, h]));
    for (const d of (vis.draw ?? []) as Json[]) {
      const roi = (d.roi as number[][]).map(P);
      g.strokeStyle = 'rgba(255,215,0,0.85)';
      g.setLineDash([6, 4]);
      g.beginPath(); roi.forEach(([x, y], i) => i ? g.lineTo(x, y) : g.moveTo(x, y)); g.closePath(); g.stroke();
      g.setLineDash([]);
      const pts = (d.pts as number[][]).map(P);
      g.strokeStyle = 'rgba(60,255,120,0.95)';
      g.beginPath();
      for (const [a, b] of BONES) { g.moveTo(pts[a][0], pts[a][1]); g.lineTo(pts[b][0], pts[b][1]); }
      g.stroke();
      g.fillStyle = '#ffffff';
      for (const [x, y] of pts) { g.beginPath(); g.arc(x, y, 2.5, 0, Math.PI * 2); g.fill(); }
      const s = states.get(d.id);
      if (s) {
        // pinch: thumb tip to index tip
        g.strokeStyle = s.pinch ? 'rgba(255,170,40,1)' : 'rgba(180,200,255,0.6)';
        g.lineWidth = s.pinch ? 4 : 1.5;
        g.beginPath(); g.moveTo(pts[4][0], pts[4][1]); g.lineTo(pts[8][0], pts[8][1]); g.stroke();
        g.lineWidth = 2;
        // the cursor the agent uses
        const [cx, cy] = P(s.cursor);
        g.strokeStyle = '#7fd4ff';
        g.beginPath(); g.arc(cx, cy, s.pinch ? 6 : 10, 0, Math.PI * 2); g.stroke();
        // label over the wrist
        const label = `#${s.id} ${s.right ? 'R' : 'L'} · ${s.sign} ${(s.sign_p * 100).toFixed(0)}%${s.pinch ? ' · pinch' : ''}`;
        g.font = 'bold 13px system-ui';
        g.textAlign = 'left';
        const tw = g.measureText(label).width;
        const [lx, ly] = [Math.min(pts[0][0], W - tw - 8), Math.min(pts[0][1] + 22, H - 6)];
        g.fillStyle = 'rgba(0,0,0,0.6)'; g.fillRect(lx - 4, ly - 15, tw + 8, 20);
        g.fillStyle = '#ffffff'; g.fillText(label, lx, ly);
      }
    }
  }

  function bars(probs: [string, number][]) {
    if (!probs?.length) return '<p class="note">No trained model loaded.</p>';
    return probs.map(([l, p]) => `<div class="prop-row"><span>${escape(l)}</span><span class="prop-value"><span style="display:inline-block;height:8px;width:${Math.round(p * 120)}px;background:var(--accent,#5aa9ff);border-radius:4px"></span> ${(p * 100).toFixed(0)}%</span></div>`).join('');
  }

  function renderPanes() {
    const v = state?.vision;
    const on = !!v?.wanted;
    shell.title('Vision', !v ? 'Waiting for Raphael…' : v.paused_for_game ? 'Webcam paused for a game'
      : on ? (v.ready ? `Webcam: ${v.ready.camera}` : 'Starting the webcam…') : 'Webcam off');
    if (!shell.view.querySelector('#vision-canvas')) {
      shell.view.innerHTML = `<div class="doc-view" style="display:flex;flex-direction:column;align-items:center;gap:8px">
        <canvas id="vision-canvas" width="640" height="480" style="width:100%;max-width:960px;aspect-ratio:4/3;border-radius:10px;background:#101418"></canvas>
        <p class="note">Red: palm detections · yellow: the rotated crop the landmark model reads · green: 21 landmarks · orange: pinch · blue ring: the hand cursor. Frames stay in memory; only landmark samples are saved.</p></div>`;
    }
    // Scene: hands, the recognition, events
    const hands = (vis?.hands ?? []) as Json[];
    const ms = vis?.ms ?? {};
    shell.sceneTitle.textContent = 'Recognition';
    shell.scene.innerHTML = `<div class="pane-section"><small>HANDS</small>
      ${hands.map(h => `<div class="tree-row lit"><span class="label">#${h.id} ${h.right ? 'right' : 'left'}: ${escape(h.sign)}</span><span class="meta">${h.pinch ? 'pinch' : `pinch ${Number(h.pinch_ratio).toFixed(2)}`}</span></div>`).join('') || '<p class="note">No hand in view.</p>'}</div>
      <div class="pane-section"><small>TRAINED SIGNS</small>${bars(vis?.sign_probs)}</div>
      <div class="pane-section"><small>DRAWN SHAPES (POINT AND DRAW)</small>${bars(vis?.motion_probs)}</div>
      <div class="pane-section"><small>EVENTS</small>${log.slice(-12).reverse().map(l => `<div class="tree-row"><span class="label">${escape(l)}</span></div>`).join('') || '<p class="note">Swipe, wave or draw a circle while pointing.</p>'}</div>`;
    // Properties: controls (rebuilt only when what they show changes, so typing isn't lost)
    const key = JSON.stringify([on, v?.running, v?.built, v?.camera, v?.cameras, status, trained, state?.bindings]);
    if (key !== lastPropsKey && !shell.props.contains(document.activeElement)) {
      lastPropsKey = key;
      const b = (state?.bindings ?? {}) as Record<string, string>;
      shell.props.innerHTML = `<div class="pane-section"><small>CAMERA</small>
        <div class="prop-row"><span>Webcam</span><button class="btn${on ? ' primary' : ''}" data-action="vision-toggle">${on ? 'Turn off' : 'Turn on'}</button></div>
        <div class="prop-row"><label for="v-camera">Camera</label><select id="v-camera">${camOptions(v?.cameras ?? [], v?.camera ?? '')}</select></div>
        <div class="prop-row"><span></span><button class="btn" data-action="vision-cameras">Refresh list</button></div>
        <p class="note">Off by default; paused in gaming mode. Also in her tray menu: Webcam gestures.</p></div>
        <div class="pane-section"><small>TEACH A GESTURE</small>
        <div class="prop-row"><label for="v-kind">Kind</label><select id="v-kind"><option value="sign">Hand sign (held still)</option><option value="motion">Shape (point and draw)</option></select></div>
        <div class="prop-row"><label for="v-label">Name</label><input id="v-label" class="field" maxlength="32" placeholder="e.g. rock_on"></div>
        <div class="prop-row"><label for="v-count">Samples</label><input id="v-count" class="field" type="number" min="20" max="2000" value="200"></div>
        <div class="prop-row"><span></span><button class="btn" data-action="vision-record">Record</button></div>
        <div class="prop-row"><span></span><span class="seg"><button class="btn" data-action="vision-train-sign">Train signs</button><button class="btn" data-action="vision-train-motion">Train shapes</button></span></div>
        ${status ? `<p class="note">${escape(status)}</p>` : ''}
        ${trained ? `<p class="note good">Trained ${escape(trained.kind)}: ${(trained.val_acc * 100).toFixed(1)}% on held-out samples (${trained.samples} samples, ${escape((trained.labels ?? []).join(', '))})</p>` : ''}
        <p class="note">Bind a new name in config.toml [vision.bindings], e.g. rock_on = "keys:ctrl+alt+r".</p></div>
        <div class="pane-section"><small>BINDINGS</small>
        ${Object.keys(b).sort().map(k => `<div class="prop-row"><span>${escape(k)}</span><span class="prop-value">${escape(b[k])}</span></div>`).join('')}
        <div class="prop-row"><span>pinch over her</span><span class="prop-value">pick up, open hand to toss</span></div>
        <div class="prop-row"><span>two hands pinch</span><span class="prop-value">move / resize the window</span></div>
        <div class="prop-row"><span>thumbs up/down</span><span class="prop-value">answers her confirm card</span></div></div>`;
      shell.props.querySelector<HTMLSelectElement>('#v-camera')?.addEventListener('change', e => {
        const camera = (e.target as HTMLSelectElement).value;
        if (camera) void send({ t: 'vision_camera', camera });
      });
    }
    shell.metrics([
      ['FPS', vis ? Number(vis.fps).toFixed(0) : '—', 'camera to gesture'],
      ['LANDMARKS', vis ? `${Number(ms.landmarks).toFixed(1)} ms` : '—', 'hand model, all hands'],
      ['PALM', vis && ms.detected ? `${Number(ms.palm).toFixed(1)} ms` : 'skipped', 'runs only to find new hands'],
      ['HANDS', String(hands.length), hands.map(h => h.sign).join(', ') || 'none in view'],
    ]);
  }

  let paneTimer: number | undefined;

  return {
    async enter() {
      renderPanes();
      draw();
      await send({ t: 'vision_get' });
      await send({ t: 'vision_watch', on: true });
      paneTimer = window.setInterval(renderPanes, 250); // the panes at 4 Hz, the picture every frame
    },
    leave() {
      window.clearInterval(paneTimer);
      void send({ t: 'vision_watch', on: false });
      imgReady = false;
      vis = null;
    },
    hub(m: Json) {
      switch (m.t) {
        case 'vfr': img.src = `data:image/jpeg;base64,${m.jpeg}`; break;
        case 'vis':
          vis = m;
          for (const e of (m.events ?? []) as Json[]) log.push(`${new Date().toLocaleTimeString()} ${e.kind} (${e.sign}) hand #${e.hand}`);
          if (log.length > 50) log.splice(0, log.length - 50);
          queueDraw();
          break;
        case 'vision_state':
          state = m;
          if (!m.vision?.running) { imgReady = false; vis = null; }
          renderPanes(); draw();
          break;
        case 'vision_status':
          if (m.recording) status = `Recording ${m.recording.label}: ${m.recording.done}/${m.recording.total}${m.recording.done === m.recording.total ? ' (done; train to use it)' : ''}`;
          if (m.trained) { trained = m.trained; status = ''; shell.notify(`Trained: ${(m.trained.val_acc * 100).toFixed(1)}% held-out accuracy`); }
          if (m.error) { status = String(m.error); shell.notify(String(m.error), true); }
          renderPanes();
          break;
        case 'studio_status': if (!shell.live().up) { state = null; renderPanes(); draw(); } break;
      }
    },
    action(name: string) {
      switch (name) {
        case 'vision-cameras': void send({ t: 'vision_cameras' }); return true;
        case 'vision-toggle': void send({ t: 'vision_set', on: !state?.vision?.wanted }); return true;
        case 'vision-record': {
          const label = shell.props.querySelector<HTMLInputElement>('#v-label')?.value.trim() ?? '';
          const kind = shell.props.querySelector<HTMLSelectElement>('#v-kind')?.value ?? 'sign';
          const count = Number(shell.props.querySelector<HTMLInputElement>('#v-count')?.value ?? 200);
          if (!label) { shell.notify('Name the gesture first', true); return true; }
          if (!state?.vision?.running) { shell.notify('Turn the webcam on first', true); return true; }
          status = `Recording ${label}: hold it in view${kind === 'motion' ? ', pointing and drawing the shape' : ''}…`;
          void send({ t: 'vision_record', kind, label, count });
          renderPanes();
          return true;
        }
        case 'vision-train-sign': case 'vision-train-motion':
          status = 'Training…';
          void send({ t: 'vision_train', kind: name.endsWith('sign') ? 'sign' : 'motion' });
          renderPanes();
          return true;
      }
      return false;
    },
  };
}

/** The camera picker: every connected camera, the chosen one selected (kept even if unplugged). */
function camOptions(cameras: string[], current: string): string {
  const list = current && !cameras.includes(current) ? [...cameras, current] : cameras;
  if (!list.length) return '<option value="">No camera found</option>';
  return list.map(c => `<option value="${escape(c)}"${c === current ? ' selected' : ''}>${escape(c)}${cameras.includes(c) ? '' : ' (not connected)'}</option>`).join('');
}

// Icon and delayed-help decoration for every command button, from Splat to Model's commands.ts.
// Icons are local coloured SVGs (public/icons) that read on both themes.
const galley = (name: string) => `/icons/galley/${name}.svg`;
const custom = (name: string) => `/icons/${name}.svg`;
type Command = { icon: string; help: string; shortcut?: string };
const commands: Record<string, Command> = {
  appearance: { icon: custom('colour'), help: 'Adjust the theme, glass tint, blur, refraction and background image.' },
  'wallpaper-default': { icon: custom('frame'), help: 'Use your Windows wallpaper as the studio background again.' },
  reload: { icon: galley('rerun'), help: 'Reload the studio page (the link to Raphael stays up).' },
  home: { icon: galley('info'), help: 'The studio and Raphael at a glance.' },
  character: { icon: custom('person'), help: 'Her outfits, bodies, forms and look.' },
  voice: { icon: custom('mic'), help: 'Her voice: engine, voice, speed and test lines.' },
  animations: { icon: galley('run'), help: 'Her 3D clip slots and Mixamo takes.' },
  wheel: { icon: custom('boxes'), help: 'The pose wheel’s 8 slots.' },
  agent: { icon: galley('gpu'), help: 'The chat model and its settings.' },
  server: { icon: galley('machine'), help: 'Let another computer at home run her chat model, so this one keeps its memory free.' },
  'server-test': { icon: custom('verify'), help: 'Try the address, sign-in and models as filled in. Nothing is saved.' },
  vision: { icon: galley('video'), help: 'The webcam: what raphael-vision sees, the hands it tracks and the gestures it recognises.' },
  'vision-toggle': { icon: galley('video'), help: 'Turn the webcam gestures on or off (also in her tray menu). Paused in gaming mode.' },
  'vision-cameras': { icon: galley('video'), help: 'Look for connected cameras again (after plugging one in).' },
  'vision-record': { icon: galley('run'), help: 'Record landmark samples of the gesture named on the right (no pictures are saved).' },
  'vision-train-sign': { icon: custom('save'), help: 'Train the hand-sign classifier on the recorded samples (in Rust, a few seconds).' },
  'vision-train-motion': { icon: custom('save'), help: 'Train the drawn-shape classifier (point and draw) on the recorded samples.' },
  'voice-engine': { icon: custom('mic'), help: 'Edit this engine’s voice: her F5 clone or a Kokoro preset voice. Apply (or Say) to use it.' },
  'voice-say': { icon: galley('run'), help: 'She says the line with the voice being edited (applied first when changed); the agent times it.', shortcut: 'Enter in the line' },
  'voice-replay': { icon: galley('rerun'), help: 'Say the last test line again.' },
  'voice-clear': { icon: galley('delete'), help: 'Clear the test history (only here).' },
  'voice-apply': { icon: custom('save'), help: 'Use this voice from her next line; it’s kept in her character.toml.' },
  'voice-reset': { icon: galley('rerun'), help: 'Back to config.toml’s voice (Apply to use it).' },
  avatars: { icon: custom('mesh'), help: 'Every 3D body she can wear: her own, the characters that ship with her, and the extra avatars.' },
  'avatar-wear': { icon: custom('save'), help: 'She wears the selected avatar on the desktop and starts in it next time.' },
  'avatar-back': { icon: galley('rerun'), help: 'Back to her own 3D body (the raphael outfit).' },
  'avatar-reload': { icon: galley('rerun'), help: 'Read models/avatars/avatars.json again (after import_avatars.ps1).' },
  'avatar-frame': { icon: custom('frame'), help: 'Frame the avatar’s whole height in the 3D view.' },
  'avatar-grid': { icon: custom('boxes'), help: 'Show or hide the floor grid in the 3D view.' },
  'char-body:2d': { icon: custom('person'), help: 'Show her drawn self on the desktop: the same character’s chibi when she has one.' },
  'char-form:serious': { icon: custom('verify'), help: 'Her serious form on the desktop (the 3D body).' },
  'char-form:chibi': { icon: custom('smooth'), help: 'Her everyday form on the desktop.' },
  'char-body': { icon: custom('mesh'), help: 'Show her 2D art or her 3D body on the desktop (remembered).' },
  'char-wear': { icon: custom('save'), help: 'She wears the outfit selected on the right, and starts in it next time (character.toml).' },
  'char-form': { icon: custom('boxes'), help: 'Her chibi or serious form, on the desktop.' },
  'char-preview': { icon: custom('frame'), help: 'Preview this form of the selected outfit here (the desktop doesn’t change).' },
  'char-frame': { icon: custom('frame'), help: 'Frame her whole height in the 3D view.', shortcut: 'Home' },
  'char-grid': { icon: custom('boxes'), help: 'Show or hide the floor grid in the 3D view.' },
  'anim-fbx': { icon: custom('open'), help: 'Copy a Mixamo FBX (Without Skin, 30 fps) into anims/mixamo/<group>/ and import it; then add it to a slot.' },
  'anim-folder': { icon: custom('open'), help: 'Show anims/mixamo in Explorer.' },
  'anim-play': { icon: galley('run'), help: 'Play the slot as she does: a random take each time.' },
  'anim-save': { icon: custom('save'), help: 'Save your copy of clip_sources.cfg (AppData; a redeploy keeps it) and have her bake the takes again.' },
  'anim-add': { icon: galley('arrow'), help: 'Add the picked take to this slot.' },
  'anim-revert': { icon: galley('rerun'), help: 'Back to the saved clip_sources.cfg.' },
  'wheel-apply': { icon: custom('save'), help: 'Send the slots to Raphael (saved in her character.toml); right-click her to try them.' },
  'wheel-reset': { icon: galley('rerun'), help: 'The built-in eight poses (Apply to use them).' },
  'wheel-revert': { icon: galley('rerun'), help: 'Back to the slots Raphael has.' },
  'wheel-render': { icon: galley('video'), help: 'Render the selected slot’s icon: her silhouette in that clip, from her 3D body (Godot, off-screen).' },
  'agent-send': { icon: galley('run'), help: 'Send the test turn, as if typed in her panel. Tools still ask on her panel before acting.', shortcut: 'Enter in the line' },
  'agent-refresh': { icon: galley('rerun'), help: 'Ollama’s models are listed when the studio connects.' },
};
const xml = (s: string) => s.replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]!));
export function installCommands() {
  const help = document.createElement('div'); help.id = 'command-help'; help.role = 'tooltip'; help.hidden = true; document.body.append(help);
  let timer: ReturnType<typeof setTimeout>;
  let anchor: HTMLButtonElement | null = null;
  const hide = () => { clearTimeout(timer); help.hidden = true; anchor?.removeAttribute('aria-describedby'); anchor = null; };
  const show = (button: HTMLButtonElement) => {
    hide(); if (!button.dataset.help) return; anchor = button;
    timer = setTimeout(() => {
      if (!button.isConnected) return;
      help.innerHTML = `<strong>${xml(button.getAttribute('aria-label') ?? button.textContent ?? 'Command')}</strong><p>${xml(button.dataset.help!)}</p>${button.dataset.shortcut ? `<footer>${xml(button.dataset.shortcut)}</footer>` : ''}`;
      help.hidden = false; button.setAttribute('aria-describedby', help.id);
      const rect = button.getBoundingClientRect(); help.style.left = `${Math.max(8, Math.min(rect.left, innerWidth - help.offsetWidth - 8))}px`; help.style.top = `${rect.bottom + help.offsetHeight + 10 < innerHeight ? rect.bottom + 7 : Math.max(8, rect.top - help.offsetHeight - 7)}px`;
    }, 550);
  };
  const decorate = () => document.querySelectorAll<HTMLButtonElement>('button[data-action],button[data-nav]').forEach(b => {
    if (b.querySelector('.command-icon')) return;
    const key = b.dataset.action ?? b.dataset.nav ?? '';
    const command = commands[`${key}:${b.dataset.body ?? b.dataset.form ?? ''}`] ?? commands[key];
    if (!command) return;
    if (!b.hasAttribute('aria-label')) b.setAttribute('aria-label', b.textContent?.trim() ?? ''); b.dataset.help = command.help;
    if (command.shortcut) b.dataset.shortcut = command.shortcut;
    b.classList.add('command');
    const icon = document.createElement('img'); icon.className = 'command-icon'; icon.src = command.icon; icon.alt = ''; icon.width = 16; icon.height = 16; icon.setAttribute('aria-hidden', 'true'); b.prepend(icon);
  });
  decorate(); new MutationObserver(decorate).observe(document.querySelector('#app')!, { childList: true, subtree: true });
  document.addEventListener('pointerover', e => { const b = (e.target as Element).closest<HTMLButtonElement>('button[data-help]'); if (b && b !== anchor) show(b); });
  document.addEventListener('pointerout', e => { if (anchor && !anchor.contains((e as PointerEvent).relatedTarget as Node)) hide(); });
  document.addEventListener('focusin', e => { const b = (e.target as Element).closest<HTMLButtonElement>('button[data-help]'); if (b) show(b); });
  document.addEventListener('focusout', hide); document.addEventListener('click', hide); window.addEventListener('resize', hide);
}

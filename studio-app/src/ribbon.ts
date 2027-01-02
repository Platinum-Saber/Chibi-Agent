// Compact ribbon markup, from Splat to Model's ribbon.ts (same helpers and classes, so its style.css
// and the icon/help decoration in commands.ts apply as they are). Every button keeps a data-action,
// which main.ts dispatches.
type Attributes = Record<string, string | boolean | undefined>;
const attributes = (a: Attributes = {}) => Object.entries(a).filter(([, v]) => v !== undefined && v !== false)
  .map(([k, v]) => v === true ? ` ${k}` : ` ${k}="${v}"`).join('');
const command = (size: 'large' | 'small') => (label: string, action: string, extra: Attributes = {}) =>
  `<button class="btn ribbon-${size}" data-action="${action}"${attributes(extra)}><span class="label">${label}</span></button>`;

/** Primary command of a group: icon over a one- or two-line label. */
export const large = command('large');
/** Secondary command: icon beside its label; up to three stack in one column. */
export const small = command('small');
export const column = (...items: string[]) => `<div class="ribbon-column">${items.join('')}</div>`;
export const group = (caption: string, ...content: string[]) =>
  `<section class="ribbon-group" role="group" aria-label="${caption}"><div class="ribbon-items">${content.join('')}</div><small>${caption}</small></section>`;
export const check = (label: string, id: string, checked = true) =>
  `<label class="ribbon-check"><input id="${id}" type="checkbox"${checked ? ' checked' : ''}> ${label}</label>`;
export const panel = (id: string, selected: boolean, content: string) =>
  `<div id="tools-${id}" class="ribbon-panel" role="tabpanel" aria-labelledby="tab-${id}"${selected ? '' : ' hidden'}>${content}</div>`;

/** The studio's tabs in display order (plan B). */
export const TABS: [id: string, label: string][] = [['home', 'Home'], ['avatars', 'Avatars'], ['character', 'Character'], ['voice', 'Voice'], ['animations', 'Animations'], ['wheel', 'Wheel'], ['agent', 'Agent'], ['server', 'Server'], ['vision', 'Vision']];
export type Tab = 'home' | 'character' | 'avatars' | 'voice' | 'animations' | 'wheel' | 'agent' | 'server' | 'vision';
export const tabs = (selected: string) => TABS.map(([id, label]) =>
  `<button id="tab-${id}" role="tab" data-tab="${id}" aria-controls="tools-${id}" aria-selected="${id === selected}" tabindex="${id === selected ? 0 : -1}" class="${id === selected ? 'selected' : ''}">${label}</button>`).join('');

/** Each tab's ribbon. Commands not wired yet in this rebuild step stay out rather than doing nothing. */
export function ribbon(selected: string) {
  const home = group('Studio', large('Appearance…', 'appearance'), column(small('Windows wallpaper', 'wallpaper-default'), small('Reload', 'reload')));
  return panel('home', selected === 'home', home)
    + panel('character', selected === 'character', group('Her body', large('2D art', 'char-body', { 'data-body': '2d' }), large('3D body', 'char-body', { 'data-body': '3d' }))
      + group('Outfit', large('Wear', 'char-wear'))
      + group('Her form', large('Everyday', 'char-form', { 'data-form': 'chibi' }), large('Serious', 'char-form', { 'data-form': 'serious' }))
      + group('Preview', large('Frame her', 'char-frame'), column(small('Floor grid', 'char-grid', { class: 'checked' }))))
    + panel('avatars', selected === 'avatars', group('Avatar', large('Wear avatar', 'avatar-wear'), column(small('Back to Raphael', 'avatar-back'), small('Rescan avatars', 'avatar-reload')))
      + group('Preview', large('Frame her', 'avatar-frame'), column(small('Floor grid', 'avatar-grid', { class: 'checked' }))))
    + panel('voice', selected === 'voice', group('Engine', large('F5 clone', 'voice-engine', { 'data-engine': 'f5' }), large('Kokoro', 'voice-engine', { 'data-engine': 'kokoro' }))
      + group('Test', large('Say line', 'voice-say'), column(small('Replay last', 'voice-replay'), small('Clear history', 'voice-clear')))
      + group('Apply', large('Apply voice', 'voice-apply'), column(small('Use config.toml’s voice', 'voice-reset'))))
    + panel('animations', selected === 'animations', group('Library', large('Add Mixamo FBX…', 'anim-fbx'), column(small('Open anims folder', 'anim-folder')))
      + group('Play', large('Play', 'anim-play'))
      + group('Apply', large('Save cfg', 'anim-save')))
    + panel('wheel', selected === 'wheel', group('Wheel', large('Apply wheel', 'wheel-apply'), column(small('Reset all 8', 'wheel-reset'), small('Revert', 'wheel-revert')))
      + group('Icon', large('Render icon', 'wheel-render')))
    + panel('agent', selected === 'agent', group('Test', large('Send test turn', 'agent-send'))
      + group('Models', column(small('Refresh from Ollama', 'agent-refresh'))))
    + panel('server', selected === 'server', group('Connection', large('Test connection', 'server-test')))
    + panel('vision', selected === 'vision', group('Camera', large('Webcam on/off', 'vision-toggle'))
      + group('Teach', large('Record samples', 'vision-record'), column(small('Train signs', 'vision-train-sign'), small('Train shapes', 'vision-train-motion'))));
}

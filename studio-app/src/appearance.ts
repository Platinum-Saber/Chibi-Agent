// Theme, glass and background-image settings, from Splat to Model's appearance.ts. Small values live
// in localStorage; a chosen background image is downscaled and kept as a blob in IndexedDB. Without
// one, the background is the Windows wallpaper (setDefaultWallpaper). Nothing leaves the machine and
// the user's original picture is never modified.
const $ = <T extends HTMLElement = HTMLElement>(selector: string) => document.querySelector<T>(selector)!;
const DATABASE = 'raphael-studio-appearance', STORE = 'files', KEY = 'wallpaper', LONG_EDGE = 2560;
const system = matchMedia('(prefers-color-scheme: dark)');
const setting = (name: string, fallback: string) => localStorage.getItem(`rs-${name}`) ?? fallback;
let wallpaperUrl = '';
let defaultWallpaper = '';
/** The background when no image was chosen: the Windows wallpaper (an asset URL), or none. */
export function setDefaultWallpaper(url: string) { defaultWallpaper = url; void applyWallpaper(); }

function database(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const request = indexedDB.open(DATABASE, 1);
    request.onupgradeneeded = () => request.result.createObjectStore(STORE);
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });
}
async function store<T>(mode: IDBTransactionMode, run: (s: IDBObjectStore) => IDBRequest<T>): Promise<T> {
  const db = await database();
  try {
    return await new Promise<T>((resolve, reject) => {
      const request = run(db.transaction(STORE, mode).objectStore(STORE));
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error);
    });
  } finally { db.close(); }
}
async function downscale(file: File): Promise<Blob> {
  const bitmap = await createImageBitmap(file);
  const scale = Math.min(1, LONG_EDGE / Math.max(bitmap.width, bitmap.height));
  const canvas = document.createElement('canvas');
  canvas.width = Math.max(1, Math.round(bitmap.width * scale)); canvas.height = Math.max(1, Math.round(bitmap.height * scale));
  canvas.getContext('2d')!.drawImage(bitmap, 0, 0, canvas.width, canvas.height); bitmap.close();
  return new Promise((resolve, reject) => canvas.toBlob(b => b ? resolve(b) : reject(new Error('The image could not be encoded.')), 'image/jpeg', 0.9));
}
/** Apply the stored background image, or the bundled wallpaper when none is stored or storage fails. */
export async function applyWallpaper(): Promise<boolean> {
  let blob: Blob | null = null;
  try { blob = (await store<Blob | undefined>('readonly', s => s.get(KEY))) ?? null; } catch { blob = null; }
  if (wallpaperUrl) URL.revokeObjectURL(wallpaperUrl);
  wallpaperUrl = blob ? URL.createObjectURL(blob) : '';
  if (blob) document.documentElement.style.setProperty('--wallpaper', `url("${wallpaperUrl}")`);
  else if (defaultWallpaper) document.documentElement.style.setProperty('--wallpaper', `url("${defaultWallpaper}")`);
  else document.documentElement.style.removeProperty('--wallpaper');
  document.documentElement.dataset.wallpaper = blob ? 'custom' : 'default';
  return !!blob;
}
export function applyAppearance() {
  const root = document.documentElement;
  const theme = setting('theme', 'dark');
  root.dataset.theme = theme === 'dark' || (theme === 'system' && system.matches) ? 'dark' : 'light';
  root.style.setProperty('--blur', `${setting('blur', '14')}px`);
  root.style.setProperty('--dim', String(Number(setting('dim', '15')) / 100));
  const strength = Number(setting('refraction', '8'));
  document.querySelector('feDisplacementMap')?.setAttribute('scale', String(strength));
  root.style.setProperty('--refracted-opacity', String(strength / 45));
  document.body.dataset.tint = setting('tint', 'glacier');
  document.body.classList.toggle('reduce-motion', setting('motion', 'full') === 'reduce');
  root.dataset.reducedMotion = String(setting('motion', 'full') === 'reduce');
  document.body.classList.toggle('opaque', setting('opaque', 'no') === 'yes');
}
export function initAppearance() { applyAppearance(); system.addEventListener('change', applyAppearance); void applyWallpaper(); }

export function openAppearance(modal: (title: string, html: string) => void, notify: (message: string, error?: boolean) => void) {
  const custom = document.documentElement.dataset.wallpaper === 'custom';
  modal('Appearance', `<p>Theme, glass and background settings are stored on this computer. Refraction is a stylized displacement effect, not physical ray tracing.</p>
<label>Theme<select id="theme"><option value="system">Follow system</option><option value="light">Light</option><option value="dark">Dark</option></select></label>
<label>Tint<select id="glass-tint"><option value="glacier">Glacier blue</option><option value="mint">Soft mint</option><option value="warm">Warm pearl</option></select></label>
<div class="setting-row"><span>Background image<small id="wallpaper-state">${custom ? 'Custom image' : 'Windows wallpaper'}</small></span><span class="setting-actions"><button class="btn" id="wallpaper-choose" type="button">Choose image…</button><button class="btn" id="wallpaper-reset" type="button"${custom ? '' : ' disabled'}>Use default</button><input id="wallpaper-file" type="file" accept="image/*" hidden></span></div>
<label>Dim background <input id="glass-dim" type="range" min="0" max="60" value="${setting('dim', '15')}"></label>
<label>Background blur <input id="glass-blur" type="range" min="0" max="32" value="${setting('blur', '14')}"></label>
<label>Refraction strength <input id="glass-refraction" type="range" min="0" max="20" value="${setting('refraction', '8')}"></label>
<label><input id="reduced-motion" type="checkbox" ${setting('motion', 'full') === 'reduce' ? 'checked' : ''}> Reduce motion</label>
<label><input id="opaque" type="checkbox" ${setting('opaque', 'no') === 'yes' ? 'checked' : ''}> Opaque panels for readability</label>`);
  const save = (name: string, value: string) => { localStorage.setItem(`rs-${name}`, value); applyAppearance(); };
  for (const [id, name] of [['theme', 'theme'], ['glass-tint', 'tint']]) {
    $<HTMLSelectElement>(`#${id}`).value = setting(name, name === 'theme' ? 'dark' : 'glacier');
    $(`#${id}`).onchange = () => save(name, $<HTMLSelectElement>(`#${id}`).value);
  }
  for (const name of ['dim', 'blur', 'refraction']) $(`#glass-${name}`).oninput = () => save(name, $<HTMLInputElement>(`#glass-${name}`).value);
  $('#reduced-motion').onchange = () => save('motion', $<HTMLInputElement>('#reduced-motion').checked ? 'reduce' : 'full');
  $('#opaque').onchange = () => save('opaque', $<HTMLInputElement>('#opaque').checked ? 'yes' : 'no');
  const refresh = (isCustom: boolean) => { $('#wallpaper-state').textContent = isCustom ? 'Custom image' : 'Windows wallpaper'; $<HTMLButtonElement>('#wallpaper-reset').disabled = !isCustom; };
  $('#wallpaper-choose').onclick = () => $<HTMLInputElement>('#wallpaper-file').click();
  $('#wallpaper-file').onchange = async () => {
    const file = $<HTMLInputElement>('#wallpaper-file').files?.[0]; if (!file) return;
    try {
      const blob = await downscale(file);
      await store('readwrite', s => s.put(blob, KEY));
      refresh(await applyWallpaper()); notify('Background image updated · stored on this computer only');
    } catch (error) { notify(`Background image not changed: ${String(error)}`, true); }
    $<HTMLInputElement>('#wallpaper-file').value = '';
  };
  $('#wallpaper-reset').onclick = async () => {
    try { await store('readwrite', s => s.delete(KEY)); } catch (error) { notify(`Stored image could not be removed: ${String(error)}`, true); }
    refresh(await applyWallpaper()); notify('Windows wallpaper restored');
  };
}

/** Forget the chosen background image: back to the Windows wallpaper. */
export async function resetWallpaper(): Promise<void> {
  try { await store('readwrite', s => s.delete(KEY)); } catch { /* nothing stored */ }
  await applyWallpaper();
}

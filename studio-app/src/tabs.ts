// What every tab module gets from the shell, and what it gives back.
export type Json = Record<string, any>;

export interface Shell {
  invoke<T = Json>(cmd: string, args?: Record<string, unknown>): Promise<T>;
  /** The viewport's content area (under the caption), the Scene and Properties panes. */
  view: HTMLElement; scene: HTMLElement; sceneTitle: HTMLElement; props: HTMLElement;
  title(caption: string, sub: string): void;
  metrics(cards: [string, string, string][]): void;
  status(s: string): void;
  notify(message: string, error?: boolean): void;
  live(): { up: boolean; why: string; last: Record<string, Json> };
}

export interface TabUi {
  /** The tab was selected: build its panes. */
  enter(): Promise<void>;
  /** Another tab was selected: release what the tab holds (a 3D viewer). */
  leave?(): void;
  /** An agent message arrived while the tab is shown. */
  hub(m: Json): void;
  /** A data-action click inside the tab (ribbon or panes); true when handled. */
  action(name: string, el: HTMLElement): boolean;
}

export const escape = (s: unknown) => String(s ?? '').replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]!));
export const ms = (v: number | null | undefined) => v == null ? '—' : `${(v / 1000).toFixed(2)} s`;
/** A range input with its value beside it; `data-key` names the setting. */
export const range = (key: string, value: number, min: number, max: number, step: number, unit = '', disabled = false) =>
  `<span class="range-cell"><input type="range" data-key="${key}" min="${min}" max="${max}" step="${step}" value="${value}"${disabled ? ' disabled' : ''}><output data-for="${key}">${value}${unit}</output></span>`;
/** The element focused inside `el` (a field being typed in or a slider being dragged): don't rebuild it. */
export const busy = (el: HTMLElement) => el.contains(document.activeElement) && document.activeElement !== document.body;

// Her thinking core on the Home page: overlay/chibi_overlay/core_fx.py ported to a 2D canvas (a
// geodesic wire sphere with bright nodes inside a low-poly cage, two tilted rings, square shards in
// cyan / violet / green light and a white-hot centre), playing its idle motion: it turns slowly and the
// shards orbit, as when she speaks quietly. The same geometry, colours and timings as the desktop's.
type V3 = [number, number, number];
const CYAN: V3 = [127, 227, 255], VIOLET: V3 = [165, 123, 255], GREEN: V3 = [120, 230, 170], WHITE: V3 = [245, 250, 255];
const SHARDS = 26;

function icosahedron(): { v: V3[]; f: [number, number, number][] } {
  const t = (1 + Math.sqrt(5)) / 2;
  const raw: V3[] = [[-1, t, 0], [1, t, 0], [-1, -t, 0], [1, -t, 0], [0, -1, t], [0, 1, t], [0, -1, -t], [0, 1, -t], [t, 0, -1], [t, 0, 1], [-t, 0, -1], [-t, 0, 1]];
  const f: [number, number, number][] = [[0, 11, 5], [0, 5, 1], [0, 1, 7], [0, 7, 10], [0, 10, 11], [1, 5, 9], [5, 11, 4], [11, 10, 2], [10, 7, 6], [7, 1, 8], [3, 9, 4], [3, 4, 2], [3, 2, 6], [3, 6, 8], [3, 8, 9], [4, 9, 5], [2, 4, 11], [6, 2, 10], [8, 6, 7], [9, 8, 1]];
  return { v: raw.map(([x, y, z]) => { const r = Math.hypot(x, y, z); return [x / r, y / r, z / r] as V3; }), f };
}

/** The icosahedron subdivided once (42 points on the sphere) and its edges. */
function geodesic(): { v: V3[]; e: [number, number][] } {
  const { v: base, f } = icosahedron();
  const v = base.slice();
  const mid = new Map<string, number>();
  const m = (a: number, b: number) => {
    const k = `${Math.min(a, b)},${Math.max(a, b)}`;
    if (!mid.has(k)) {
      const p: V3 = [0, 1, 2].map(i => (v[a][i] + v[b][i]) / 2) as V3;
      const r = Math.hypot(...p);
      v.push([p[0] / r, p[1] / r, p[2] / r]);
      mid.set(k, v.length - 1);
    }
    return mid.get(k)!;
  };
  const edges = new Set<string>();
  for (const [a, b, c] of f) {
    const ab = m(a, b), bc = m(b, c), ca = m(c, a);
    for (const tri of [[a, ab, ca], [b, bc, ab], [c, ca, bc], [ab, bc, ca]]) {
      for (let i = 0; i < 3; i++) { const x = tri[i], y = tri[(i + 1) % 3]; edges.add(`${Math.min(x, y)},${Math.max(x, y)}`); }
    }
  }
  return { v, e: [...edges].map(s => s.split(',').map(Number) as [number, number]) };
}

const SPHERE = geodesic();
const CAGE = (() => {
  const { v, f } = icosahedron();
  const e = new Set<string>();
  for (const t of f) for (const [a, b] of [[t[0], t[1]], [t[1], t[2]], [t[2], t[0]]]) e.add(`${Math.min(a, b)},${Math.max(a, b)}`);
  return { v, e: [...e].map(s => s.split(',').map(Number) as [number, number]) };
})();

function rot([x, y, z]: V3, ay: number, ax: number, az = 0): V3 {
  [x, z] = [x * Math.cos(ay) + z * Math.sin(ay), -x * Math.sin(ay) + z * Math.cos(ay)];
  [y, z] = [y * Math.cos(ax) - z * Math.sin(ax), y * Math.sin(ax) + z * Math.cos(ax)];
  [x, y] = [x * Math.cos(az) - y * Math.sin(az), x * Math.sin(az) + y * Math.cos(az)];
  return [x, y, z];
}
const rgba = ([r, g, b]: V3, a: number) => `rgba(${r},${g},${b},${Math.max(0, Math.min(255, a)) / 255})`;

export class CoreCanvas {
  private readonly canvas = document.createElement('canvas');
  private readonly ctx: CanvasRenderingContext2D;
  private spin = 0;
  private shards: number[][];
  private last = 0;
  private raf = 0;
  private readonly observer: ResizeObserver;

  constructor(private readonly host: HTMLElement) {
    this.canvas.className = 'core-canvas';
    host.appendChild(this.canvas);
    this.ctx = this.canvas.getContext('2d')!;
    // seeded like CoreFX(seed=7) closely enough: the shards only need to be spread out
    let s = 7;
    const rnd = (a: number, b: number) => { s = (s * 16807) % 2147483647; return a + (b - a) * (s / 2147483647); };
    this.shards = Array.from({ length: SHARDS }, () => [rnd(0, 2 * Math.PI), rnd(0.3, 1.6), rnd(-0.5, 0.5), rnd(0.05, 0.12), rnd(0.6, 1.4)]);
    this.observer = new ResizeObserver(() => this.resize());
    this.observer.observe(host);
    this.resize();
    // 30 fps like the 3D view (Saber's cap for animations; measured 47 % of a core at 60): every
    // other animation frame is skipped
    let due = 0;
    const tick = (now: number) => {
      this.raf = requestAnimationFrame(tick);
      if (now < due) return;
      due = now + 1000 / 30 - 1;
      const dt = this.last ? Math.min((now - this.last) / 1000, 0.1) : 0;
      this.last = now;
      this.update(dt);
      this.paint();
    };
    this.raf = requestAnimationFrame(tick);
  }

  private resize() {
    const dpr = Math.min(devicePixelRatio, 1.25);
    this.canvas.width = Math.max(1, this.host.clientWidth * dpr);
    this.canvas.height = Math.max(1, this.host.clientHeight * dpr);
  }

  /** core_fx.py update() at rest: shown, not thinking, no voice: a slow turn, the shards orbit. */
  private update(dt: number) {
    this.spin += dt * 0.55;
    for (const sh of this.shards) {
      sh[0] += dt * sh[4] * 0.7;
      sh[1] += (1.15 + 0.3 * Math.sin(sh[0] * 3) - sh[1]) * Math.min(1, dt * 1.5);
    }
  }

  private paint() {
    const p = this.ctx, w = this.canvas.width, h = this.canvas.height;
    p.clearRect(0, 0, w, h);
    const r = Math.min(w, h) * 0.2, scale = r / 27, bright = 0.55, t = this.spin;
    p.save();
    p.translate(w / 2, h / 2);
    const proj = (v: V3, radius: number, ay: number, ax: number, az = 0): [number, number, number] => {
      const [x, y, z] = rot(v, ay, ax, az);
      const f = 3.2 / (3.2 + z);
      return [x * radius * f, y * radius * f, z];
    };
    const line = (a: number[], b: number[], col: string, width: number) => { p.strokeStyle = col; p.lineWidth = width; p.beginPath(); p.moveTo(a[0], a[1]); p.lineTo(b[0], b[1]); p.stroke(); };
    const dot = (q: number[], rad: number, col: string) => { p.fillStyle = col; p.beginPath(); p.arc(q[0], q[1], rad, 0, Math.PI * 2); p.fill(); };
    // glow behind everything
    let g = p.createRadialGradient(0, 0, 0, 0, 0, r * 1.6);
    g.addColorStop(0, rgba([255, 255, 255], 230 * bright)); g.addColorStop(0.18, rgba(CYAN, 150 * bright));
    g.addColorStop(0.45, rgba(GREEN, 60 * bright)); g.addColorStop(0.75, rgba(VIOLET, 35 * bright)); g.addColorStop(1, 'rgba(0,0,0,0)');
    p.fillStyle = g; p.beginPath(); p.arc(0, 0, r * 1.6, 0, Math.PI * 2); p.fill();
    // outer cage: low-poly, counter-rotating
    let pts = CAGE.v.map(v => proj(v, r * 1.25, -t * 0.6, 0.5 + t * 0.2, 0.2));
    for (const [i, j] of CAGE.e) line(pts[i], pts[j], rgba([220, 240, 200], 140 * ((2 - (pts[i][2] + pts[j][2]) / 2) / 3) * bright), 1.0 * scale);
    for (const q of pts) dot(q, 2.2 * scale, rgba(WHITE, 200 * (1 - q[2]) / 2 * bright + 40));
    // rings
    [[0.9, WHITE], [-1.2, CYAN]].forEach(([tilt, col], k) => {
      p.strokeStyle = rgba(col as V3, 170 * bright); p.lineWidth = (2.2 - k * 0.8) * scale; p.beginPath();
      for (let i = 0; i <= 32; i++) {
        const u = 2 * Math.PI * i / 32;
        const q = proj([Math.cos(u), 0, Math.sin(u)], r * (0.95 + 0.12 * k), t * (0.8 - 0.3 * k), tilt as number);
        if (i === 0) p.moveTo(q[0], q[1]); else p.lineTo(q[0], q[1]);
      }
      p.stroke();
    });
    // geodesic sphere
    pts = SPHERE.v.map(v => proj(v, r * 0.72, t, 0.35 + t * 0.4));
    for (const [i, j] of SPHERE.e) line(pts[i], pts[j], rgba((i + j) % 3 ? CYAN : VIOLET, 190 * ((2 - (pts[i][2] + pts[j][2]) / 2) / 3) * bright), 0.9 * scale);
    for (const q of pts) if (q[2] < 0.2) dot(q, 1.6 * scale, rgba(WHITE, 230 * bright));
    // shards
    for (const [ang, rad, hgt, size] of this.shards) {
      const q = proj([Math.cos(ang) * rad, hgt, Math.sin(ang) * rad], r, t * 0.3, 0.4);
      const s = size * r * (3.2 / (3.2 + q[2]));
      p.save(); p.translate(q[0], q[1]); p.rotate(ang * 1.5);
      p.fillStyle = rgba(q[2] < 0 ? WHITE : CYAN, 200 * (0.5 + 0.5 * bright) * Math.max(0.15, (1.2 - q[2]) / 2.2));
      p.fillRect(-s / 2, -s / 2, s, s);
      p.restore();
    }
    // white-hot centre
    g = p.createRadialGradient(0, 0, 0, 0, 0, r * 0.38);
    g.addColorStop(0, 'rgba(255,255,255,1)'); g.addColorStop(0.5, rgba([255, 255, 255], 160 * bright)); g.addColorStop(1, 'rgba(255,255,255,0)');
    p.fillStyle = g; p.beginPath(); p.arc(0, 0, r * 0.38, 0, Math.PI * 2); p.fill();
    p.restore();
  }

  dispose() { cancelAnimationFrame(this.raf); this.observer.disconnect(); this.canvas.remove(); }
}

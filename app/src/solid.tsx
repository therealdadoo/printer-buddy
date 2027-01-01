import { forwardRef, useEffect, useImperativeHandle, useRef } from 'react';
import { solid } from './api';
import { t } from './i18n';

// The 3D view. The graphics card does the work, and only when something has changed: no picture is drawn while nothing moves.

export type V3 = [number, number, number];
export type Ink = V3;
/** Lines of a print, four numbers for each point; what they mean is told in layers.rs. */
export interface Lines { points: Uint16Array; from: V3; unit: number }
/** Triangles, three numbers for each corner. */
export interface Mesh { corners: Uint16Array; size: V3; unit: number }
export interface Shape extends Lines { starts: number[]; step: number }

export const ink = (hex: string): Ink => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255) as Ink;
const dot = (a: V3, b: V3) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const plus = (a: V3, b: V3, k = 1): V3 => [a[0] + b[0] * k, a[1] + b[1] * k, a[2] + b[2] * k];

export const getShape = async (all: boolean): Promise<Shape> => { const { head, numbers } = await solid<Omit<Shape, 'points'>>('shape', { all }); return { ...head, points: numbers }; };
export const getMesh = async (args: object): Promise<Mesh> => { const { head, numbers } = await solid<Omit<Mesh, 'corners'>>('mesh', args); return { ...head, corners: numbers }; };

const LIGHT = `vec3 lit(vec3 n, vec3 c){ return c * (0.34 + 0.62 * max(dot(n, normalize(vec3(-0.45, 0.6, 0.66))), 0.0) + 0.14 * max(dot(n, normalize(vec3(0.8, 0.1, 0.6))), 0.0)); }`;
// A printed line is a flat, rounded bar. It is drawn as a strip that always faces the viewer and is as wide as the bar looks from there.
const LINE_VS = `#version 300 es
precision highp float; precision highp int;
layout(location=0) in uvec4 a; layout(location=1) in uvec4 b;
uniform mat4 uAll; uniform mat3 uSee; uniform vec3 uEye, uFrom; uniform float uUnit, uWide, uPixel; uniform uint uShow; uniform vec3 uInk[16];
flat out vec3 vInk, vSide, vFace; out float vT; flat out float vRound;
void main(){
  uint kind = a.w & 15u; float high = float(a.w >> 5) * 0.01;
  if ((a.w & 16u) != 0u || (uShow >> kind & 1u) == 0u) { gl_Position = vec4(2.0, 2.0, 2.0, 1.0); return; }
  vec3 p = uFrom + vec3(a.xyz) * uUnit, q = uFrom + vec3(b.xyz) * uUnit; p.z -= high * 0.5; q.z -= high * 0.5;
  vec3 d = q - p; float far = length(d); d = far > 0.0 ? d / far : vec3(1.0, 0.0, 0.0);
  float wide = kind == 15u ? 0.12 : uWide; if (kind == 15u) high = 0.12;
  bool last = gl_VertexID > 1; vec3 at = last ? q : p, v = normalize(uEye - at);
  vec3 s = cross(d, v); float l = length(s); s = l > 1e-4 ? s / l : vec3(0.0, 0.0, 1.0);
  vec3 flat_ = vec3(-d.y, d.x, 0.0); float f = length(flat_); flat_ = f > 1e-4 ? flat_ / f : vec3(1.0, 0.0, 0.0);
  float x = dot(s, flat_) * wide * 0.5, z = s.z * high * 0.5, r = max(length(vec2(x, z)), 1e-6);
  vec3 rim = (flat_ * x * wide * 0.5 + vec3(0.0, 0.0, z * high * 0.5)) / r;
  float t = (gl_VertexID & 1) == 0 ? -1.0 : 1.0;
  vec3 at2 = at + rim * t + d * (last ? 1.0 : -1.0) * wide * 0.4;
  gl_Position = uAll * vec4(at2, 1.0);
  // Lines that are thinner than a pixel would flicker if each of them were round.
  vRound = smoothstep(1.0, 3.0, 2.0 * r / (uPixel * gl_Position.w));
  vT = t; vInk = uInk[kind]; vSide = uSee * s; vFace = uSee * normalize(cross(s, d) * (dot(cross(s, d), v) < 0.0 ? -1.0 : 1.0));
}`;
const LINE_FS = `#version 300 es
precision highp float; flat in vec3 vInk, vSide, vFace; in float vT; flat in float vRound; uniform float uDim; out vec4 o; ${LIGHT}
void main(){ float t = vT * vRound * 0.9; o = vec4(lit(normalize(vSide * t + vFace * sqrt(1.0 - t * t)), vInk) * uDim, 1.0); }`;
const MESH_VS = `#version 300 es
precision highp float; layout(location=0) in vec3 a;
uniform mat4 uAll; uniform mat3 uSee, uTurn; uniform vec3 uFrom, uMove, uEye; uniform float uUnit; out vec3 vAt; out float vZ;
void main(){ vec3 p = uTurn * (uFrom + a * uUnit) + uMove; vAt = uSee * (p - uEye); vZ = p.z; gl_Position = uAll * vec4(p, 1.0); }`;
const MESH_FS = `#version 300 es
precision highp float; in vec3 vAt; in float vZ; uniform vec3 uInk; uniform float uName, uTop; out vec4 o; ${LIGHT}
void main(){
  if (uName > 0.0) { float z = clamp(vZ / uTop, 0.0, 1.0) * 255.0; o = vec4(uName / 255.0, floor(z) / 255.0, fract(z), 1.0); return; }
  vec3 n = normalize(cross(dFdx(vAt), dFdy(vAt))); o = vec4(lit(n.z < 0.0 ? -n : n, uInk), 1.0);
}`;
const FLAT_VS = `#version 300 es
precision highp float; layout(location=0) in vec3 a; uniform mat4 uAll; void main(){ gl_Position = uAll * vec4(a, 1.0); }`;
const FLAT_FS = `#version 300 es
precision highp float; uniform vec3 uInk; out vec4 o; void main(){ o = vec4(uInk, 1.0); }`;

type Program = { p: WebGLProgram; at: (n: string) => WebGLUniformLocation | null };
/** Where the viewer is. Lengths in mm, `pixel`: the size of a pixel at a distance of 1. */
export interface Eye { all: Float32Array; see: Float32Array; eye: V3; right: V3; up: V3; back: V3; pixel: number; width: number; height: number; far: number }

/** Draws for one canvas. What it is given is sent to the graphics card once, and taken away when a picture does not need it any more. */
export class Pen {
  private g: WebGL2RenderingContext;
  private known = new Map<object, { b: WebGLBuffer; n: number; used: boolean }>();
  private ps: Record<'line' | 'mesh' | 'flat', Program>;
  e!: Eye;
  constructor(canvas: HTMLCanvasElement) {
    const g = canvas.getContext('webgl2', { antialias: true, alpha: false, powerPreference: 'low-power' });
    if (!g) throw new Error('no 3D');
    this.g = g;
    const make = (vs: string, fs: string): Program => {
      const p = g.createProgram();
      for (const [kind, text] of [[g.VERTEX_SHADER, vs], [g.FRAGMENT_SHADER, fs]] as const) { const s = g.createShader(kind)!; g.shaderSource(s, text); g.compileShader(s); g.attachShader(p, s); g.deleteShader(s); }
      g.linkProgram(p);
      if (!g.getProgramParameter(p, g.LINK_STATUS)) throw new Error(g.getProgramInfoLog(p) ?? 'no 3D');
      const names = new Map<string, WebGLUniformLocation | null>();
      return { p, at: (n) => { if (!names.has(n)) names.set(n, g.getUniformLocation(p, n)); return names.get(n)!; } };
    };
    this.ps = { line: make(LINE_VS, LINE_FS), mesh: make(MESH_VS, MESH_FS), flat: make(FLAT_VS, FLAT_FS) };
  }
  private data(d: Uint16Array | Float32Array) {
    const { g, known } = this;
    let k = known.get(d);
    if (!k) { k = { b: g.createBuffer()!, n: d.length, used: true }; known.set(d, k); g.bindBuffer(g.ARRAY_BUFFER, k.b); g.bufferData(g.ARRAY_BUFFER, d, g.STATIC_DRAW); }
    k.used = true;
    g.bindBuffer(g.ARRAY_BUFFER, k.b);
  }
  private use(name: keyof Pen['ps']) { const p = this.ps[name], { g, e } = this; g.useProgram(p.p); g.uniformMatrix4fv(p.at('uAll'), false, e.all); return p; }
  begin(e: Eye, back: Ink) { const { g } = this; this.e = e; g.viewport(0, 0, e.width, e.height); g.clearColor(...back, 1); g.enable(g.DEPTH_TEST); g.depthFunc(g.LEQUAL); g.clear(g.COLOR_BUFFER_BIT | g.DEPTH_BUFFER_BIT); }
  end() { for (const [d, k] of this.known) { if (!k.used) { this.g.deleteBuffer(k.b); this.known.delete(d); } k.used = false; } }
  /** The first `n` points. `show`: a bit for every kind of line. */
  lines(l: Lines, n: number, o: { wide: number; show: number; inks: Float32Array; dim?: number }) {
    if (n < 2) return;
    const { g, e } = this, p = this.use('line');
    this.data(l.points);
    for (const i of [0, 1]) { g.enableVertexAttribArray(i); g.vertexAttribIPointer(i, 4, g.UNSIGNED_SHORT, 8, i * 8); g.vertexAttribDivisor(i, 1); }
    g.uniformMatrix3fv(p.at('uSee'), false, e.see); g.uniform3fv(p.at('uEye'), e.eye); g.uniform3fv(p.at('uFrom'), l.from); g.uniform1f(p.at('uUnit'), l.unit); g.uniform1f(p.at('uWide'), o.wide); g.uniform1f(p.at('uPixel'), e.pixel);
    g.uniform1ui(p.at('uShow'), o.show); g.uniform3fv(p.at('uInk'), o.inks); g.uniform1f(p.at('uDim'), o.dim ?? 1);
    g.drawArraysInstanced(g.TRIANGLE_STRIP, 0, 4, n - 1);
    for (const i of [0, 1]) { g.vertexAttribDivisor(i, 0); if (i) g.disableVertexAttribArray(i); }
  }
  /** `name` (1 to 255) writes that number and the height into the picture instead of a colour, to find out what lies under the pointer. */
  mesh(m: Mesh, o: { ink: Ink; turn?: number; scale?: number; at?: V3; name?: number; top?: number }) {
    const { g, e } = this, p = this.use('mesh'), k = o.scale ?? 1, a = ((o.turn ?? 0) * Math.PI) / 180, c = Math.cos(a) * k, s = Math.sin(a) * k;
    this.data(m.corners);
    g.enableVertexAttribArray(0); g.vertexAttribPointer(0, 3, g.UNSIGNED_SHORT, false, 6, 0);
    g.uniformMatrix3fv(p.at('uSee'), false, e.see); g.uniformMatrix3fv(p.at('uTurn'), false, [c, s, 0, -s, c, 0, 0, 0, k]); g.uniform3fv(p.at('uMove'), o.at ?? [0, 0, 0]); g.uniform3fv(p.at('uEye'), e.eye);
    g.uniform3f(p.at('uFrom'), -m.size[0] / 2, -m.size[1] / 2, 0); g.uniform1f(p.at('uUnit'), m.unit); g.uniform3fv(p.at('uInk'), o.ink); g.uniform1f(p.at('uName'), o.name ?? 0); g.uniform1f(p.at('uTop'), o.top ?? 1);
    g.drawArrays(g.TRIANGLES, 0, m.corners.length / 3);
  }
  flat(points: Float32Array, how: 'lines' | 'fan', color: Ink) {
    const { g } = this, p = this.use('flat');
    this.data(points);
    g.enableVertexAttribArray(0); g.vertexAttribPointer(0, 3, g.FLOAT, false, 0, 0); g.uniform3fv(p.at('uInk'), color);
    g.drawArrays(how === 'fan' ? g.TRIANGLE_FAN : g.LINES, 0, points.length / 3);
  }
  /** The `name` at a place in the picture, counted from its top, and how high the point is (0 to 1). At an edge two names mix, so the most frequent one around counts. */
  under(x: number, y: number): { name: number; high: number } {
    const b = new Uint8Array(36), { g } = this, n = new Map<number, number>();
    g.readPixels(Math.round(x) - 1, this.e.height - 2 - Math.round(y), 3, 3, g.RGBA, g.UNSIGNED_BYTE, b);
    for (let i = 0; i < 36; i += 4) n.set(b[i], (n.get(b[i]) ?? 0) + 1);
    const name = [...n].sort((p, q) => q[1] - p[1])[0][0];
    for (let i = 0; i < 36; i += 4) if (b[i] === name) return { name, high: (b[i + 1] + b[i + 2] / 255) / 255 };
    return { name, high: 0 };
  }
  /** Gives the memory back at once. */
  drop(c: HTMLCanvasElement) {
    for (const k of this.known.values()) this.g.deleteBuffer(k.b);
    this.known.clear();
    for (const p of Object.values(this.ps)) this.g.deleteProgram(p.p);
    setTimeout(() => { if (!c.isConnected) this.g.getExtension('WEBGL_lose_context')?.loseContext(); }, 0);
  }
}

export interface Room { x: [number, number]; y: [number, number]; round: boolean; blocked?: [[number, number], [number, number]] | null }
export interface Bed { top: Float32Array; grid: Float32Array; edge: Float32Array; taken?: Float32Array }
/** The printer's plate with a line for every centimetre, a hair below what stands on it. */
export function bed({ x, y, round, blocked }: Room): Bed {
  const z = -0.1, m = [(x[0] + x[1]) / 2, (y[0] + y[1]) / 2], r = [(x[1] - x[0]) / 2, (y[1] - y[0]) / 2];
  const rim: number[][] = round ? Array.from({ length: 96 }, (_, i) => [m[0] + r[0] * Math.cos((i * Math.PI) / 48), m[1] + r[1] * Math.sin((i * Math.PI) / 48)]) : [[x[0], y[0]], [x[1], y[0]], [x[1], y[1]], [x[0], y[1]]];
  const grid: number[] = [], half = (v: number, k: number) => (round ? r[1 - k] * Math.sqrt(Math.max(0, 1 - ((v - m[k]) / r[k]) ** 2)) : r[1 - k]);
  for (let v = x[0] + 10; v < x[1] - 0.01; v += 10) grid.push(v, m[1] - half(v, 0), z + 0.02, v, m[1] + half(v, 0), z + 0.02);
  for (let v = y[0] + 10; v < y[1] - 0.01; v += 10) grid.push(m[0] - half(v, 1), v, z + 0.02, m[0] + half(v, 1), v, z + 0.02);
  const taken: number[] = [];
  if (blocked) {
    const [[a, b], [c, d]] = blocked, put = (...p: number[]) => taken.push(p[0], p[1], z + 0.04, p[2], p[3], z + 0.04);
    put(a, c, b, c); put(b, c, b, d); put(b, d, a, d); put(a, d, a, c);
    for (let s = 3; s < b - a + d - c; s += 3) put(a + Math.min(s, b - a), c + Math.max(0, s - (b - a)), a + Math.max(0, s - (d - c)), c + Math.min(s, d - c));
  }
  return {
    top: new Float32Array(rim.flatMap((p) => [p[0], p[1], z])), grid: new Float32Array(grid),
    edge: new Float32Array(rim.flatMap((p, i) => { const q = rim[(i + 1) % rim.length]; return [p[0], p[1], z + 0.03, q[0], q[1], z + 0.03]; })), taken: taken.length ? new Float32Array(taken) : undefined,
  };
}
const BED = { top: ink('#181d3d'), grid: ink('#2d3563'), edge: ink('#8f98c4') };
export const SHEET = ink('#10142b');
export function drawBed(p: Pen, b: Bed) {
  // From below, the plate would hide everything.
  if (p.e.back[2] > 0) p.flat(b.top, 'fan', BED.top);
  p.flat(b.grid, 'lines', BED.grid);
  if (b.taken) p.flat(b.taken, 'lines', BED.edge);
  p.flat(b.edge, 'lines', BED.edge);
}

/** What the keys and buttons around the view can do with it. */
export interface Handle { turn: (yaw: number, pitch: number) => void; zoom: (by: number) => void; reset: () => void }
export interface Hold { move: (x: number, y: number) => void; up: () => void }
/** The point on the height `z` that lies under a place in the picture. */
export function under(e: Eye, x: number, y: number, z: number): V3 | null {
  const d = plus(plus(plus([0, 0, 0], e.back, -1), e.right, (x - e.width / 2) * e.pixel), e.up, (e.height / 2 - y) * e.pixel);
  const k = (z - e.eye[2]) / d[2];
  return Number.isFinite(k) && k > 0 ? plus(e.eye, d, k) : null;
}
/** Where a point is in the picture, in its pixels. */
export function shown(e: Eye, p: V3): [number, number] | null {
  const q = plus(p, e.eye, -1), far = -dot(q, e.back);
  return far > 0 ? [e.width / 2 + dot(q, e.right) / far / e.pixel, e.height / 2 - dot(q, e.up) / far / e.pixel] : null;
}

const VIEW = { yaw: 0.6, pitch: 0.6, zoom: 1, at: [0, 0, 0] as V3 }, SLOPE = Math.tan(Math.PI / 12);
/** A view that the pointer turns, moves and zooms. `middle` and `radius`: a ball that is to be seen as a whole. */
export const Solid = forwardRef<Handle, { middle: V3; radius: number; /** What the picture depends on. Only when one of these changes is it drawn anew. */ when: unknown[]; paint: (p: Pen, over: CanvasRenderingContext2D, dpr: number) => void; /** Takes hold of what lies under the pointer, if there is something. */ grab?: (p: Pen, x: number, y: number) => Hold | null; /** This computer cannot draw in 3D. */ fail: () => void }>(function Solid(props, ref) {
  const box = useRef<HTMLDivElement>(null), canvas = useRef<HTMLCanvasElement>(null), over = useRef<HTMLCanvasElement>(null);
  const pen = useRef<Pen | null>(null), view = useRef({ ...VIEW }), frame = useRef(0), latest = useRef(props);
  latest.current = props;
  const eye = (): Eye => {
    const { yaw, pitch, zoom, at } = view.current, { middle, radius } = latest.current, c = canvas.current!;
    const [sy, cy, sp, cp] = [Math.sin(yaw), Math.cos(yaw), Math.sin(pitch), Math.cos(pitch)], w = c.width, h = c.height;
    const back: V3 = [sy * cp, -cy * cp, sp], right: V3 = [cy, sy, 0], up: V3 = [-sy * sp, cy * sp, cp];
    const small = Math.min(w, h), pixel = (2 * SLOPE) / small, whole = (radius * 1.05) / Math.sin(Math.atan(SLOPE)), far = whole / zoom, e = plus(plus(middle, at), back, far);
    // The nearest and the farthest that is drawn. The plate reaches further than the print.
    const reach = Math.max(radius, 400) * 3 + Math.hypot(...at), near = Math.max(far - reach, far * 0.02, 0.1), end = far + reach;
    const kx = 2 / (pixel * w), ky = 2 / (pixel * h), a = (end + near) / (near - end), b = (2 * end * near) / (near - end), x = -dot(e, right), y = -dot(e, up), z = -dot(e, back);
    return {
      all: new Float32Array([right[0] * kx, up[0] * ky, back[0] * a, -back[0], right[1] * kx, up[1] * ky, back[1] * a, -back[1], right[2] * kx, up[2] * ky, back[2] * a, -back[2], x * kx, y * ky, z * a + b, -z]),
      see: new Float32Array([right[0], up[0], back[0], right[1], up[1], back[1], right[2], up[2], back[2]]), eye: e, right, up, back, pixel, width: w, height: h, far,
    };
  };
  // A computer that needs long for a picture gets smaller ones while the view moves.
  const pace = useRef({ taken: [] as number[], slow: false, still: 0 }), moving = useRef(false);
  const draw = () => {
    const c = canvas.current, o = over.current, b = box.current, p = pen.current, g = o?.getContext('2d');
    if (!c || !o || !b || !p || !g || !b.clientWidth) return;
    const dpr = window.devicePixelRatio || 1, w = Math.round(b.clientWidth * dpr), h = Math.round(b.clientHeight * dpr);
    const part = moving.current && pace.current.slow ? 0.5 : 1, cw = Math.round(w * part), ch = Math.round(h * part);
    if (c.width !== cw || c.height !== ch) { c.width = cw; c.height = ch; }
    if (o.width !== w || o.height !== h) { o.width = w; o.height = h; }
    g.setTransform(1, 0, 0, 1, 0, 0); g.clearRect(0, 0, w, h); g.setTransform(1 / part, 0, 0, 1 / part, 0, 0);
    const from = performance.now(), { taken } = pace.current;
    p.begin(eye(), SHEET); latest.current.paint(p, g, dpr * part); p.end();
    // Reading one pixel waits until the picture is done. The first ones tell enough.
    if (moving.current && taken.length < 4) { p.under(1, 1); taken.push(performance.now() - from); pace.current.slow = taken.length > 1 && Math.min(...taken) > 40; }
    c.dataset.drawn = String(+(c.dataset.drawn ?? 0) + 1);
  };
  const soon = () => { cancelAnimationFrame(frame.current); frame.current = requestAnimationFrame(draw); };
  useEffect(soon, props.when);
  /** The view moves now, and rests when nothing more comes. */
  const moves = () => { moving.current = true; clearTimeout(pace.current.still); pace.current.still = window.setTimeout(() => { moving.current = false; soon(); }, 200); soon(); };
  const act: Handle = {
    turn: (yaw, pitch) => { const v = view.current; v.yaw += yaw; v.pitch = Math.max(-1.55, Math.min(1.55, v.pitch + pitch)); moves(); },
    zoom: (by) => { const v = view.current; v.zoom = Math.max(0.3, Math.min(60, v.zoom * by)); moves(); },
    reset: () => { view.current = { ...VIEW }; soon(); },
  };
  useImperativeHandle(ref, () => act);
  useEffect(() => {
    const c = canvas.current!, b = box.current!;
    const start = () => { try { pen.current = new Pen(c); soon(); } catch { latest.current.fail(); } };
    // The graphics card can be taken away, such as when its driver is updated, and comes back later.
    const lost = (e: Event) => { e.preventDefault(); pen.current = null; };
    c.addEventListener('webglcontextlost', lost); c.addEventListener('webglcontextrestored', start);
    start();
    const seen = new ResizeObserver(soon);
    seen.observe(b);
    const wheel = (e: WheelEvent) => {
      e.preventDefault();
      const r = b.getBoundingClientRect(), by = Math.exp(-e.deltaY * 0.0015), v = view.current, old = eye(), was = v.zoom;
      act.zoom(by);
      // What lies under the pointer stays there.
      const part = (1 - was / v.zoom) * old.far * old.pixel * (old.width / r.width);
      v.at = plus(plus(v.at, old.right, (e.clientX - r.left - r.width / 2) * part), old.up, -(e.clientY - r.top - r.height / 2) * part);
    };
    b.addEventListener('wheel', wheel, { passive: false });
    return () => { c.removeEventListener('webglcontextlost', lost); c.removeEventListener('webglcontextrestored', start); seen.disconnect(); b.removeEventListener('wheel', wheel); cancelAnimationFrame(frame.current); clearTimeout(pace.current.still); pen.current?.drop(c); pen.current = null; };
  }, []);

  const drag = useRef<{ last: [number, number]; pan: boolean; hold: Hold | null; k: number } | null>(null);
  /** Where the pointer is, in pixels of the picture in which it took hold. */
  const place = (e: React.PointerEvent, k: number): [number, number] => { const r = box.current!.getBoundingClientRect(); return [(e.clientX - r.left) * k, (e.clientY - r.top) * k]; };
  const down = (e: React.PointerEvent) => {
    if (drag.current || !pen.current) return;
    const pan = e.button !== 0 || e.shiftKey, k = canvas.current!.width / box.current!.clientWidth;
    let hold: Hold | null = null;
    if (!pan && latest.current.grab) { const [x, y] = place(e, k); pen.current.begin(eye(), [0, 0, 0]); hold = latest.current.grab(pen.current, x, y); draw(); }
    drag.current = { last: [e.clientX, e.clientY], pan, hold, k }; e.currentTarget.setPointerCapture(e.pointerId);
  };
  const move = (e: React.PointerEvent) => {
    const d = drag.current;
    if (!d) return;
    const dx = e.clientX - d.last[0], dy = e.clientY - d.last[1];
    d.last = [e.clientX, e.clientY];
    if (d.hold) { moves(); d.hold.move(...place(e, d.k)); }
    else if (d.pan) { const v = view.current, o = eye(), k = o.far * o.pixel * (canvas.current!.width / box.current!.clientWidth); v.at = plus(plus(v.at, o.right, -dx * k), o.up, dy * k); moves(); } else act.turn(-dx * 0.008, dy * 0.008);
  };
  const up = () => { const d = drag.current; drag.current = null; d?.hold?.up(); };
  return <div className="solid" ref={box} onPointerDown={down} onPointerMove={move} onPointerUp={up} onPointerCancel={up} onContextMenu={(e) => e.preventDefault()} onDoubleClick={() => { if (!props.grab) act.reset(); }}><canvas ref={canvas} /><canvas className="over" ref={over} aria-hidden="true" /></div>;
});

/** 3D, or from above. */
export function Views({ three, set, none }: { three: boolean; set: (three: boolean) => void; none: boolean }) {
  return <div className="views" role="group" aria-label={t('View')}>
    <button type="button" className={three ? 'btn on' : 'btn'} aria-pressed={three} disabled={none} title={none ? t('This computer cannot show the 3D view. Its graphics driver may need an update.') : undefined} onClick={() => set(true)}>{t('3D')}</button>
    <button type="button" className={three ? 'btn' : 'btn on'} aria-pressed={!three} onClick={() => set(false)}>{t('From above')}</button>
  </div>;
}

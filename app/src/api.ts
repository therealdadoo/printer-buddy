import { invoke, isTauri } from '@tauri-apps/api/core';

export type Fit = 'fits' | 'tight' | 'change' | 'unknown';
export interface Forecast { fit: Fit; need: number; after: number; layer: number | null; at: number | null }
export interface Job {
  file: string; layer: number; layers: number; progress: number; started: number; left_s: number | null;
  used: number; planned: number | null; exact: boolean; color: string | null; material: string | null; forecast: Forecast | null; parts: number;
}
export interface Printer {
  id: number; kind: 'cc2' | 'klipper' | 'octoprint' | 'prusa' | 'bambu'; /** It takes orders from the app; and files with prints. */ obeys: boolean; prints: boolean; /** Followed on a real one by now. */ tested: boolean; name: string; model: string; host: string; needs_code: boolean; link: boolean; on: boolean; state: string; note: string;
  heard: number; /** Messages a second. */ rate: number; firmware: string; status: string | null; /** What it does within that. */ step: string | null; last: { ended: number; result: string | null } | null; nozzle: [number | null, number | null]; bed: [number | null, number | null];
  chamber: number | null; fans: (number | null)[]; camera: boolean; light: boolean | null; filament: boolean | null; alarms: number[] | null; /** Maintenance tasks that are due. */ care: number;
  /** What the printer says about a fault of its own. */ fault: string | null; /** How its camera hangs: degrees clockwise, after flipping. */ lens: { flip_x?: boolean; flip_y?: boolean; turn?: number } | null;
  sending: Sending | null; spool: number | null; job: Job | null; free: number | null;
}
/** A file on its way to a printer. */
export interface Sending { name: string; step: 'sending' | 'checking' | 'starting'; part: number; problem: string | null }
/** What can be set for one file. What is not given stays as it is in the slicer. */
export interface Tune { filament?: string | null; nozzle?: number | null; bed?: number | null; supports?: boolean | null; brim?: string | null; infill?: number | null; walls?: number | null; layer?: number | null; /** Percent of its size. */ scale?: number | null; /** Degrees on the plate. */ turn?: number | null; /** Other settings, by their name in the slicer. */ more?: Record<string, string> }
/** One setting of the chosen slicer. */
export interface Opt { key: string; group: string; label: string; unit: string; percent: boolean; signed: boolean; whole: boolean; switch: boolean; choices: [string, string][]; /** Nothing: as the printer has it. */ value: string | null }
/** `whole`: the slicer itself has listed them; `idle`: so many were set for another slicer. */
export interface Options { list: Opt[]; whole: boolean; idle: number }
export interface Preset { name: string; tune: Tune }
export type LineKind = 'other' | 'outer' | 'inner' | 'overhang' | 'infill' | 'solid' | 'top' | 'bottom' | 'bridge' | 'gap' | 'support' | 'support_face' | 'edge' | 'tower' | 'ironing' | 'travel';
export interface Layers { heights: number[]; reach: [[number, number], [number, number]] | null; room: [[number, number], [number, number]] | null; round: boolean; /** How wide a line is in mm, if the file tells. */ width: number | null }
/** X and Y in turn, in hundredths of a millimetre. */
export interface Layer { z: number; lines: [LineKind, number[]][]; cut: boolean }
export interface TuneState { usual: { tune: Tune; plate: string | null; material: string | null; nozzle: [number, number]; layer: [number, number]; brims: string[] }; set: Tune; filament: string | null }
/** A filament that the slicer has settings for. `short` leaves out the printer. */
export interface Filament { name: string; short: string; material: string; own: boolean; density: number | null; nozzle: number | null; bed: number | null }
export interface PrintCheck {
  problems: string[]; warnings: string[]; short: boolean; need: number | null; after: number | null; time: number | null; material: string | null;
  label: { printer: string | null; nozzle: number | null; bed: number | null; plate: string | null; diameter: string | null; supports: boolean | null };
  smooth: boolean; name: string; ticket: string;
}
export interface Spool {
  id: number; name: string; material: string; color: string; nominal: number; reel: number | null; added: number; finished: number | null;
  /** The exact type, such as "PLA Silk"; empty if not given. */
  variant: string; brand: string; maker: string; batch: string; nozzle: string; bed: string; diameter: number; low: number | null; reel_err: number; reel_kind: number | null;
  balance: { left: number | null; err: number; weighed: number | null; factor: number; learned: boolean }; metres: number | null; printer?: number;
}
/** All spools of the same filament. `low`: grams below which the app warns. */
export interface Stock { key: string; name: string; color: string; spools: number[]; there: number; left: number; err: number; unknown: number; low: number; own: boolean; level: '' | 'low' | 'gone' }
/** A kind of reel; sizes in mm. */
export interface Reel { id: number; name: string; grams: number | null; err: number; outer: number | null; hub: number | null; depth: number | null }
export interface Question { id: number; printer: number; job: number | null; kind: string; t: number; title: string; text: string }
export interface Folder { id: number; path: string; deep: boolean; problem: string | null; files: number; full: boolean; reading: boolean; checked: number | null }
export interface LogLine { id: number; t: number; kind: string; text: string }
export interface Snapshot {
  now: number; version: string; printers: Printer[]; spools: Spool[]; stock: Stock[]; reels: Reel[]; low: number; questions: Question[]; folders: Folder[]; events: LogLine[];
  /** Another text means that the list of files has changed. */ files_state: string;
  /** Those in use, and the names of the printers that each one is for. */
  slicers: { id: string; name: string; problem: string | null; now: string | null; waiting: number; for: string[] }[];
  work: Work;
  settings: { language: string | null; theme: string | null; custom: string | null; on_close: string | null; camera: string | null; notify: string | null; fw_check: string | null };
  /** When the list of firmware was read last. */ firmware_checked: number | null;
  update: Update;
  /** Copies of the data. `back`: one took its place at this start; `failed`: why that did not work; `problem`: why none could be made. */
  backup: { last: number | null; problem: string | null; failed: string | null; back: { made: number; damaged: boolean } | null };
}
/** A copy of the data. `why` is null for a file that the user put there. */
export interface Copy { file: string; made: number; size: number; why: string | null; problem?: string; spools: number; prints: number; printers: number; version: string | null }
/** New versions of the app. `there`: it can look for them and install them; `page`: it has a page on GitHub; `from`: the version before, right after an update. */
export interface Update { there: boolean; page: boolean; auto: boolean; checked: number | null; step: '' | 'looking' | 'loading' | 'loaded' | 'installing'; part: number; problem: string | null; from: string | null; new: { version: string; notes: string; skipped: boolean } | null }
/** What goes on in the background. `part`: from 0 to 1; `said`: told by the slicer itself, not guessed from the time. */
export interface Work { now: { path: string; name: string; by: string; printer: number | null; part: number; said: boolean } | null; waiting: string[]; done: { name: string; good: boolean } | null }
/** Why a print does not fit on the plate, and what would help. `others`: printers that have room for it. */
export interface Trouble { size: [number, number, number]; room: [number, number, number]; beside: boolean; turn: number | null; lay: boolean; scale: number; others: number[] }
/** Filament per day, oldest first, and the newest prints. `unknown`: prints in these days without a known amount. */
export interface History {
  days: { t: number; g: number }[]; unknown: number; first: number | null;
  prints: { printer: number; file: string; ended: number; secs: number; result: string | null; grams: number | null; about: boolean }[];
}
/** Time, nozzle, its target, bed. Without values: the connection was lost here. */
export type Sample = [number, number | null, number, number | null];
/** The next picture of a camera. Neither a picture nor a problem: nothing new yet. */
export interface Shot { n: number; picture: Blob | null; problem: string | null }
/** A part on a plate. `at`: its middle, seen from the middle of the plate; `pose`: how it is tipped over; `shape`: its outline in the list. */
export interface PlateItem { path: string; /** Size and time of the model. */ stamp?: [number, number]; pose?: number[]; scale: number; turn: number; at: [number, number]; name?: string; shape?: number; problem?: string }
/** Parts as they lie, with what is wrong with them, by their number. `left`: no room was found for these. */
export interface PlateLook { items: PlateItem[]; shapes: { size: [number, number, number]; rings: [number, number][][] }[]; room: { size: [number, number, number]; round: boolean; blocked: [[number, number], [number, number]] | null; known: boolean }; touch: number[]; out: number[]; tall: number[]; left: number[]; /** Room between the parts in mm: as it was used, and as the print settings need it. */ gap: number; need: { gap: number; why: 'supports' | 'brim' | null }; /** How near to the edge they had to be put, in mm, if that is nearer than usual. */ close: number | null }
export interface FileRow {
  folder: number; path: string; plate: string; name: string; need?: number; time?: number | null; material?: string | null; printer?: string | null;
  slicer?: string | null; layers?: number; level: Fit | 'none'; label: string; after?: number | null; /** The layer at which the spool would be empty. */ out?: number | null;
  /** The need and time are an estimate from the shape, not a slicer's numbers. */
  about?: boolean; changed: number; /** When it came into the folder, if the disk tells. */ added: number | null; /** The app can make it larger, smaller or turn it. */ resizes: boolean; trouble?: Trouble; picture: boolean; box?: [number, number, number] | null; fill?: Fill | null; own?: boolean; problem?: string | null;
  /** The user's slicer can work out exact numbers for this file. */
  slices: boolean; slicing: '' | 'now' | 'waiting';
  /** Sliced, and still true? Not when the file or the slicer's settings changed since. */
  sliced: '' | 'yes' | 'file' | 'settings' | 'failed';
  /** Opened in the slicer. With a project of its own, or not; and whether the user's file has changed since. */
  linked: { project: boolean; moved: boolean } | null;
  exact: { by: string; names: [string, string] | null; took: number; peak: number | null; problem: string | null; old: boolean; plates: number } | null;
  /** A sliced file is there that can go to the printer. */
  ready: boolean;
  /** A plate that was put together here, and what is wrong with it. */
  set?: { parts: number; wrong: string | null };
  /** This file has print settings of its own. */
  tuned: boolean;
}
/** A file of a project. `there`: it is still in the folders. */
export interface ProjectFile { path: string; plate: string; name: string; count: number; done: number; /** Copies in a print that runs at this moment. */ now: number; there: boolean; /** What each copy needs of other files, by their number in the project. */ needs: { file: number; each: number }[]; /** Only on the Dashboard. */ row?: FileRow | null }
/** `need` and `time`: for all that is still to print; `unknown`: copies without a number; `set`: what uses the spool best, by the number of the file, and what is left `after` it. */
export interface Project { id: number; name: string; files: ProjectFile[]; count: number; done: number; need: number; time: number; about: boolean; unknown: number; set: { file: number; copies: number }[]; after: number | null }
/** What fits on the spool of a printer. `least`: the smallest of what does not. */
export interface Fitting { free: number | null; count: number; files: FileRow[]; least: FileRow | null; all: number; reading: number; projects: Project[] }
export interface SlicerState {
  /** `all`: those on this computer; `make`: the one in use. */
  name: string; make: string | null; all: { id: string; name: string }[];
  exe: string | null; names: [string, string, string] | null; problem: string | null; testing: boolean; close: boolean; filament: string | null;
  /** Its settings are for the chosen printer, and not for another one. */ sure: boolean; /** The printer settings that the user named. */ machine: string | null;
  test: { grams?: number; time?: number; took?: number; peak?: number | null; problem?: string } | null;
}
/** One file as one printer sees it. `busy`: why it cannot start a print now. */
export interface Target extends FileRow { id: number; busy: string | null }
export interface Fill { walls: number; infill: number; layer: number; top: number; bottom: number; supports: boolean }
export interface LedgerLine { t: number; kind: 'open' | 'measure' | 'weigh' | 'empty' | 'use' | 'live'; text: string; change: number | null; left: number | null }
/** `ran`: hours printed, `ago`: days gone by, `part`: of the interval, all since `done`. */
export interface CareTask { id: number; name: string; how: string; hours: number | null; days: number | null; done: number | null; ran: number | null; ago: number | null; part: number | null; level: 'unknown' | 'ok' | 'soon' | 'due' }
/** The Maintenance screen. `blocked`: why the printer takes no orders now; `heat`: when the app turns off the heat; `disk`: bytes free and in all. */
export interface Care {
  tasks: CareTask[]; first: number | null; own: { name: string; t: number | null; now: boolean }[];
  /** How long the printer has printed. `whole`: its record goes back to its start; `full`: it lets go of old prints. */
  printed: { record: { secs: number; prints: number; whole: boolean; full: boolean; from: number | null } | null; known: number; total: { hours: number; read: number; t: number } | null };
  firmware: { have: string | null; latest: string | null; newer: boolean; known: boolean; checked: number | null };
  at: (number | null)[]; homed: string; usb: boolean | number | null; fans: (number | null)[]; disk: [number, number] | null; blocked: string | null; heat: number | null; /** How hot it may get. */ limits: { nozzle: number; bed: number } | null;
}
export interface Found { kind: Printer['kind']; name: string; model: string; host: string; serial: string; needs_code: boolean; lan_only: boolean }

export const inApp = isTauri();
/** The one of these two that looks like a path on this computer. */
export const like = (windows: string, others: string) => (navigator.userAgent.includes('Windows') ? windows : others);

/** Asks the part of the app that does the counting. In a browser this goes to the development server. */
export async function call<T = unknown>(name: string, args: object = {}): Promise<T> {
  if (inApp) return invoke<T>('call', { name, args });
  const r = await fetch('/call', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ name, args }) });
  const v = await r.json();
  if (!r.ok) throw v;
  return v as T;
}

/** Waits a moment for a camera picture other than number `seen`. The layout of the bytes is told in camera.rs. */
export async function film(printer: number, seen: number): Promise<Shot> {
  let b: ArrayBuffer;
  if (inApp) b = await invoke<ArrayBuffer>('film', { printer, seen });
  else {
    const r = await fetch('/film', { method: 'POST', body: JSON.stringify({ printer, seen }) });
    if (!r.ok) throw await r.json();
    b = await r.arrayBuffer();
  }
  const d = new DataView(b), kind = d.getUint8(4), rest = b.slice(5);
  return { n: d.getUint32(0, true), picture: kind === 1 ? new Blob([rest], { type: 'image/jpeg' }) : null, problem: kind === 2 ? new TextDecoder().decode(rest) : null };
}

/** Shapes for the 3D view, as numbers. The layout of the bytes is told at `solid` in api.rs. */
export async function solid<T>(name: string, args: object): Promise<{ head: T; numbers: Uint16Array }> {
  let b: ArrayBuffer;
  if (inApp) b = await invoke<ArrayBuffer>('solid', { name, args });
  else {
    const r = await fetch('/solid', { method: 'POST', body: JSON.stringify({ name, args }) });
    if (!r.ok) throw await r.json();
    b = await r.arrayBuffer();
  }
  const n = new DataView(b).getUint32(0, true), head = JSON.parse(new TextDecoder().decode(new Uint8Array(b, 4, n)));
  return { head, numbers: new Uint16Array(b, 4 + n, head.n) };
}

/** Printers that keep no list of their prints for others. */
export const listless = (p: Printer) => p.kind === 'prusa' || p.kind === 'bambu';

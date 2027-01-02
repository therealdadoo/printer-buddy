import { createContext, useContext } from 'react';
import type { Printer, Snapshot, Spool } from './api';

export type Screen = 'Dashboard' | 'Printers' | 'Spools' | 'Files' | 'Logs' | 'Maintenance';
export const SCREENS: Screen[] = ['Dashboard', 'Printers', 'Spools', 'Files', 'Logs', 'Maintenance'];

export interface Ctx {
  snap: Snapshot;
  printer: Printer | undefined;
  pick: (id: number) => void;
  /** The spool shown on the Spools screen. */
  spool: Spool | undefined;
  pickSpool: (id: number) => void;
  go: (s: Screen) => void;
  /** Runs an action, shows `done` or what went wrong, and refreshes. Resolves to undefined on failure. */
  act: <T>(name: string, args: object, done?: string | ((v: T) => string)) => Promise<T | undefined>;
  say: (text: string, bad?: boolean) => void;
  /** What was said last, and whether it is bad news. */
  said: [string, boolean];
  /** The ledger of the chosen spool is shown. */
  ledger: boolean;
  setLedger: (on: boolean) => void;
  weighing: boolean;
  /** On the screen that is shown, or on another one. */
  setWeighing: (on: boolean, where?: Screen) => void;
  /** The file that the Files page is asked to show. */
  aim: { path?: string; plate?: string; /** And asks there whether to print it. */ print?: boolean; /** Or a project; 0 stands for all. */ project?: number; /** Which was just made, and is asked for its name. */ fresh?: boolean } | null;
  show: (path: string, more?: { plate?: string; print?: boolean }) => void;
  showProject: (id: number, fresh?: boolean) => void;
  adding: boolean; report: () => void; /** Shows the copies of the data. */ backup: () => void;
  setAdding: (on: boolean) => void;
}
export const Context = createContext<Ctx>(null!);
export const useApp = () => useContext(Context);

export const stateClass = (p: Printer) =>
  p.state === 'fault' ? 'bad' : p.state === 'printing' ? 'ok' : p.state === 'paused' || p.state === 'connecting' ? 'warn' : p.on ? 'main' : p.link ? 'bad' : 'dim';
export const shelf = (s: Snapshot) => s.spools.filter((x) => !x.finished);

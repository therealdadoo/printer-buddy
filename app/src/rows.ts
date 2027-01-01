import { useEffect, useRef, useState } from 'react';
import { call } from './api';

/** The newest answer to `name` for a printer. It is asked for again whenever `state` changes, but never twice at once. */
export function useLatest<T>(name: string, printer: number | undefined, state: string): T | null {
  const [data, setData] = useState<T | null>(null);
  const latest = useRef({ state, printer }), busy = useRef(false), here = useRef(true);
  latest.current = { state, printer };
  useEffect(() => { here.current = true; return () => { here.current = false; }; }, []);
  useEffect(() => {
    if (busy.current) return;
    busy.current = true;
    (async () => {
      for (let seen = ''; here.current && seen !== latest.current.state;) {
        seen = latest.current.state;
        const began = performance.now();
        try { const v = await call<T>(name, { printer: latest.current.printer }); if (here.current) setData(v); } catch { /* the next change asks again */ }
        // While thousands of files are read, this list must not keep the computer busy.
        await new Promise((r) => setTimeout(r, Math.min(3000, (performance.now() - began) * 4)));
      }
      busy.current = false;
    })();
  }, [state]);
  return data;
}

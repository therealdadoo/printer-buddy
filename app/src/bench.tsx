import { useEffect, useRef, useState } from 'react';
import type { FileRow, SlicerState } from './api';
import { useApp } from './ctx';
import { useChanged } from './parts';
import { Settings } from './print';
import { about, Source } from './preview';
import { LayerView } from './layers';
import { Window } from './window';
import { grams, span } from './format';
import { t } from './i18n';

/** One file in a window of its own: its layers, and every setting of the chosen slicer. */
export function Bench({ f, slicer, asked, close }: { f: FileRow; slicer: SlicerState; asked: () => void; close: () => void }) {
  const { said } = useApp(), [old] = useState(said);
  const [edited, setEdited] = useState(false), [sure, setSure] = useState(false);
  // The numbers before the last change, to see what it brings.
  const [before, setBefore] = useState<{ need?: number; time?: number | null }>();
  const seen = useRef({ need: f.need, time: f.time, about: f.about });
  useChanged([f.need, f.time, f.about].join('|'), () => { const old = seen.current; if (!old.about && !f.about) setBefore(old); seen.current = { need: f.need, time: f.time, about: f.about }; });
  useEffect(() => { if (!edited) setSure(false); }, [edited]);
  const leave = () => (edited ? setSure(true) : close());
  return <Window name="bench" label={t('Layers and settings of {}', f.name)} leave={leave} head={<>
      <h2 className="any">{f.name}</h2>
      <span><span className="dim">{t('Needs')}</span> <strong className="fil">{f.need == null ? t('not known') : about(f, grams(f.need, f.need < 100 ? 1 : 0))}</strong>{before?.need != null && f.need != null && <span className="dim"> {t('before: {}', grams(before.need, before.need < 100 ? 1 : 0))}</span>}</span>
      <span><span className="dim">{t('Time')}</span> <strong>{f.time ? about(f, span(f.time)) : t('not known')}</strong>{before?.time != null && f.time != null && <span className="dim"> {t('before: {}', span(before.time))}</span>}</span>
      <button type="button" className="btn" onClick={leave}>{t('Close')}</button>
    </>}>
    {/* The line at the foot of the page is behind this window. */}
    <div role="status" className={said === old || !said[0] ? '' : said[1] ? 'said any bad' : 'said any ok'}>{said === old ? '' : said[0]}</div>
    {sure && <div className="confirm" role="group" aria-label={t('Close')}><div>{t('You have changed settings, but not sliced with them. They are lost when you close this.')}</div><div className="row"><button type="button" className="btn" onClick={close}>{t('Close without them')}</button><button type="button" className="go" onClick={() => setSure(false)}>{t('Stay here')}</button></div></div>}
    <div className={f.slices ? 'two' : 'one'}>
      <LayerView f={f} />
      {f.slices && <div className="side view">
        <Source f={f} slicer={slicer} asked={asked} />
        <Settings f={f} slicer={slicer} asked={asked} edited={setEdited} whole />
      </div>}
    </div>
  </Window>;
}

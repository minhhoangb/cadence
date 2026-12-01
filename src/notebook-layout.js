((root) => {
  'use strict';
  const GAP = 16;
  const clamp = (value, min, max) => Math.min(Math.max(value, min), max);
  function validateLayouts(value) {
    if (value === undefined) return {};
    const invalid = () => { throw Error('Invalid notebook layout.'); };
    if (!value || typeof value !== 'object' || Array.isArray(value)) invalid();
    const result = {};
    for (const [tab, frames] of Object.entries(value)) {
      if (!['writing', 'goals', 'library'].includes(tab) || !frames || typeof frames !== 'object' || Array.isArray(frames) || Object.keys(frames).length > 5000) invalid();
      result[tab] = Object.fromEntries(Object.entries(frames).map(([key, box]) => {
        if (!key || key.length > 180 || !box || !['x', 'y', 'w', 'h'].every(name => Number.isFinite(box[name])) || box.x < 0 || box.w <= 0 || box.x + box.w > 1.000001 || box.y < 0 || box.y > Number.MAX_SAFE_INTEGER || box.h < 48 || box.h > Number.MAX_SAFE_INTEGER) invalid();
        return [key, { x: box.x, y: box.y, w: box.w, h: box.h }];
      }));
    }
    return result;
  }
  function changeBox(box, kind, dx, dy, width, minHeight) {
    const next = { ...box };
    if (kind === 'move') { next.x = clamp(box.x + dx, 0, width - box.w); next.y = clamp(box.y + dy, 0, Number.MAX_SAFE_INTEGER); }
    else { next.w = clamp(box.w + dx, Math.min(200, width), width - box.x); next.h = clamp(box.h + dy, Math.max(48, minHeight), Number.MAX_SAFE_INTEGER); }
    return next;
  }
  function resolve(boxes, width, priorityId = '') {
    const placed = [];
    const order = [...boxes].sort((a, b) => (b.id === priorityId) - (a.id === priorityId) || a.y - b.y);
    for (const source of order) {
      const box = { ...source, w: clamp(source.w, Math.min(200, width), width), h: Math.max(48, source.h), y: Math.max(0, source.y) };
      box.x = clamp(source.x, 0, width - box.w);
      let collision;
      do {
        collision = placed.find(other => box.x < other.x + other.w + GAP - 1 && other.x < box.x + box.w + GAP - 1 && box.y < other.y + other.h + GAP - 1 && other.y < box.y + box.h + GAP - 1);
        if (collision) box.y = collision.y + collision.h + GAP;
      } while (collision);
      placed.push(box);
    }
    return boxes.map(source => placed.find(box => box.id === source.id));
  }
  function mount(container, { frames, saved = {}, editing = false, onSave }) {
    const doc = container.ownerDocument;
    const view = doc.defaultView;
    const canvas = doc.createElement('div');
    canvas.className = 'nb-canvas' + (editing ? ' is-editing' : '');
    const hint = doc.createElement('p');
    hint.className = 'nb-layout-hint';
    hint.textContent = 'Drag a handle to move a frame or its corner to resize. You can also use arrow keys; Escape cancels a drag.';
    hint.hidden = !editing;
    container.append(hint, canvas);
    const entries = [];
    let boxes = [];
    let active = null;
    let disposed = false;
    let observer;
    let frameRequest = null;
    const width = () => Math.max(1, canvas.clientWidth || container.clientWidth);
    function createHandle(text, className, label) {
      const handle = doc.createElement('button'); handle.type = 'button'; handle.className = className; handle.textContent = text;
      handle.setAttribute('aria-label', label); handle.title = label; handle.hidden = !editing;
      return handle;
    }
    for (const spec of frames) {
      const frame = doc.createElement('section'); frame.className = 'nb-frame'; frame.dataset.frameId = spec.id;
      const body = doc.createElement('div'); body.className = 'nb-frame-body'; body.append(spec.node);
      const drag = createHandle('⠿ ' + spec.title, 'nb-frame-drag', 'Move frame ' + spec.title);
      const resize = createHandle('↘', 'nb-frame-resize', 'Resize frame ' + spec.title);
      frame.append(body, drag, resize); canvas.append(frame);
      const entry = { ...spec, frame, body, drag, resize };
      entries.push(entry);
      for (const [handle, kind] of [[drag, 'move'], [resize, 'resize']]) {
        handle.addEventListener('pointerdown', event => {
          if (!editing || active || (event.button !== undefined && event.button !== 0)) return;
          event.preventDefault();
          const rect = canvas.getBoundingClientRect();
          active = { entry, kind, pointerId: event.pointerId, startX: event.clientX - rect.left, startY: event.clientY - rect.top, baseline: boxes.map(box => ({ ...box })), box: { ...boxes.find(box => box.id === entry.id) }, snapshot: structuredClone(saved), handle, changed: false };
          handle.setPointerCapture?.(event.pointerId);
          frame.style.zIndex = '2';
        });
        handle.addEventListener('keydown', event => {
          if (!editing || active || !['ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight'].includes(event.key)) return;
          event.preventDefault();
          const distance = event.shiftKey ? 64 : 16;
          const dx = event.key === 'ArrowRight' ? distance : event.key === 'ArrowLeft' ? -distance : 0;
          const dy = event.key === 'ArrowDown' ? distance : event.key === 'ArrowUp' ? -distance : 0;
          const box = boxes.find(box => box.id === entry.id);
          applyChange(entry, changeBox(box, kind, dx, dy, width(), 48), boxes, entry.id);
          persist();
        });
      }
    }
    function applyStyles(next) {
      boxes = next;
      for (const box of boxes) {
        const entry = entries.find(item => item.id === box.id);
        Object.assign(entry.frame.style, { left: box.x + 'px', top: box.y + 'px', width: box.w + 'px', height: box.h + 'px' });
      }
      canvas.style.height = Math.max(100, ...boxes.map(box => box.y + box.h + GAP)) + 'px';
    }
    function initialLayout() {
      if (disposed || active) return;
      const available = width();
      const rowStarts = new Map();
      let bottom = 0;
      const next = entries.map(entry => {
        const stored = saved[(available < 600 ? 'compact:' : '') + entry.id];
        const fraction = available >= 600 ? entry.w || 1 : 1;
        const left = available >= 600 ? entry.x || 0 : 0;
        const w = clamp(stored ? stored.w * available : fraction * (available + GAP) - GAP, Math.min(200, available), available);
        const x = clamp(stored ? stored.x * available : left * (available + GAP), 0, available - w);
        entry.frame.style.width = w + 'px';
        const natural = Math.ceil(entry.body.scrollHeight + 2);
        const row = available >= 600 && entry.row;
        const y = stored?.y ?? (row && rowStarts.has(row) ? rowStarts.get(row) : bottom);
        const h = Math.max(48, natural, stored?.h || 0);
        if (row) rowStarts.set(row, y);
        bottom = Math.max(bottom, y + h + GAP);
        return { id: entry.id, x, y, w, h };
      });
      applyStyles(resolve(next, available));
    }
    function applyChange(entry, changed, baseline, priorityId) {
      entry.frame.style.width = changed.w + 'px';
      changed.h = Math.max(changed.h, Math.ceil(entry.body.scrollHeight + 2));
      applyStyles(resolve(baseline.map(box => box.id === entry.id ? changed : box), width(), priorityId));
    }
    function persist() {
      // A newly appearing scrollbar can change the available width during a gesture.
      for (let pass = 0; pass < 2; pass++) {
        const available = width();
        const fitted = resolve(boxes, available);
        for (const box of fitted) {
          const entry = entries.find(item => item.id === box.id);
          entry.frame.style.width = box.w + 'px';
          box.h = Math.max(box.h, Math.ceil(entry.body.scrollHeight + 2));
        }
        applyStyles(resolve(fitted, available));
        if (width() === available) break;
      }
      const available = width();
      const scope = available < 600 ? 'compact:' : '';
      const positions = Object.fromEntries(boxes.map(box => [scope + box.id, { x: box.x / available, w: box.w / available, y: box.y, h: box.h }]));
      saved = { ...saved, ...positions };
      onSave(saved);
    }
    function move(event) {
      if (!active || event.pointerId !== active.pointerId) return;
      event.preventDefault();
      const rect = canvas.getBoundingClientRect();
      const dx = event.clientX - rect.left - active.startX;
      const dy = event.clientY - rect.top - active.startY;
      if (Math.abs(dx) + Math.abs(dy) < 2 && !active.changed) return;
      active.changed = true;
      // Measure the content minimum in applyChange, after applying the new width.
      const changed = changeBox(active.box, active.kind, dx, dy, width(), 48);
      applyChange(active.entry, changed, active.baseline, active.entry.id);
    }
    function finish(event) {
      if (!active || event.pointerId !== active.pointerId) return;
      move(event);
      const gesture = active; active = null; gesture.entry.frame.style.zIndex = '';
      if (gesture.changed) persist();
    }
    function cancel() {
      if (!active) return;
      const gesture = active; active = null; saved = gesture.snapshot; gesture.entry.frame.style.zIndex = '';
      applyStyles(gesture.baseline);
    }
    function escape(event) { if (event.key === 'Escape' && active) { event.preventDefault(); cancel(); } }
    function schedule() {
      if (disposed || active || frameRequest !== null) return;
      frameRequest = view.requestAnimationFrame(() => { frameRequest = null; initialLayout(); });
    }
    doc.addEventListener('pointermove', move);
    doc.addEventListener('pointerup', finish);
    doc.addEventListener('pointercancel', cancel);
    doc.addEventListener('keydown', escape);
    view.addEventListener('blur', cancel);
    if (view.ResizeObserver) {
      observer = new view.ResizeObserver(schedule);
      observer.observe(canvas);
      entries.forEach(entry => observer.observe(entry.body));
    }
    initialLayout();
    return { destroy() {
      disposed = true; cancel(); observer?.disconnect();
      if (frameRequest !== null) view.cancelAnimationFrame(frameRequest);
      doc.removeEventListener('pointermove', move); doc.removeEventListener('pointerup', finish); doc.removeEventListener('pointercancel', cancel); doc.removeEventListener('keydown', escape); view.removeEventListener('blur', cancel);
    } };
  }
  const api = { validateLayouts, changeBox, resolve, mount };
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
  else root.NotebookLayout = api;
})(typeof window === 'undefined' ? globalThis : window);

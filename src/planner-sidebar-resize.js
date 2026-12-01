(() => {
  'use strict';
  const sidebar = document.getElementById('plan-sub-sidebar');
  const handle = document.getElementById('planner-sidebar-resizer');
  const app = document.querySelector('.app');
  const nav = document.querySelector('.nav');
  const storageKey = 'planner_sidebar_width';
  let preferred = null;
  let drag = null;
  try {
    const saved = Number(localStorage.getItem(storageKey));
    if (Number.isFinite(saved) && saved >= 196 && saved <= 440) preferred = saved;
  } catch { /* Width remains usable when preferences cannot be read. */ }

  function maximum() {
    return Math.max(196, Math.min(440, app.clientWidth - nav.getBoundingClientRect().width - 320));
  }
  function apply(width) {
    if (width !== null) sidebar.style.width = Math.round(Math.max(196, Math.min(maximum(), width))) + 'px';
    handle.setAttribute('aria-valuemin', '196');
    handle.setAttribute('aria-valuemax', String(Math.round(maximum())));
    handle.setAttribute('aria-valuenow', String(Math.round(sidebar.getBoundingClientRect().width)));
  }
  function save() {
    preferred = sidebar.getBoundingClientRect().width;
    try { localStorage.setItem(storageKey, String(preferred)); } catch { /* Keep the session width. */ }
  }
  function finish(cancel) {
    if (!drag) return;
    const previous = drag;
    drag = null;
    document.body.classList.remove('planner-sidebar-resizing');
    if (cancel) {
      sidebar.style.width = previous.style;
      apply(null);
    } else save();
    if (handle.hasPointerCapture(previous.id)) handle.releasePointerCapture(previous.id);
  }
  handle.addEventListener('pointerdown', (event) => {
    if (event.button !== 0 || drag) return;
    event.preventDefault();
    handle.focus();
    drag = { id: event.pointerId, x: event.clientX, width: sidebar.getBoundingClientRect().width, style: sidebar.style.width };
    handle.setPointerCapture(event.pointerId);
    document.body.classList.add('planner-sidebar-resizing');
  });
  handle.addEventListener('pointermove', (event) => {
    if (drag?.id === event.pointerId) apply(drag.width + event.clientX - drag.x);
  });
  handle.addEventListener('pointerup', (event) => { if (drag?.id === event.pointerId) finish(false); });
  handle.addEventListener('pointercancel', () => finish(true));
  handle.addEventListener('lostpointercapture', () => finish(true));
  window.addEventListener('blur', () => finish(true));
  handle.addEventListener('keydown', (event) => {
    if (event.key === 'Escape' && drag) { event.preventDefault(); finish(true); return; }
    if (drag || !['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return;
    event.preventDefault();
    const width = sidebar.getBoundingClientRect().width;
    apply(event.key === 'Home' ? 196 : event.key === 'End' ? maximum()
      : width + (event.key === 'ArrowRight' ? 1 : -1) * (event.shiftKey ? 48 : 16));
    save();
  });
  const observer = new ResizeObserver(() => { if (!drag) apply(preferred); });
  observer.observe(app);
  observer.observe(nav);
  apply(preferred);
})();

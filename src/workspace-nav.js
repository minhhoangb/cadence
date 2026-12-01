(() => {
  'use strict';

  const sidebar = document.querySelector('.workspace-sidebar');
  const tabs = [...sidebar.querySelectorAll(':scope > .nav-item[data-view]')];
  const list = document.createElement('div');
  list.className = 'workspace-tabs';
  list.setAttribute('role', 'group');
  list.setAttribute('aria-label', 'Workspace tabs');
  tabs[0].before(list);
  const status = document.createElement('div');
  status.className = 'nav-reorder-status';
  status.setAttribute('role', 'status');
  sidebar.append(status);

  const rows = tabs.map((tab) => {
    const row = document.createElement('div');
    row.className = 'workspace-tab';
    row.dataset.view = tab.dataset.view;
    const handle = document.createElement('button');
    handle.type = 'button';
    handle.className = 'nav-reorder-handle';
    const label = tab.textContent.trim();
    handle.setAttribute('aria-label', 'Reorder ' + label);
    handle.title = 'Drag to reorder ' + label + '. Or use Arrow Up / Arrow Down.';
    handle.innerHTML = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M5 6h14M5 12h14M5 18h14"/></svg>';
    tab.title = label;
    row.append(tab, handle);
    list.append(row);
    return row;
  });

  try {
    const saved = JSON.parse(localStorage.getItem('workspace_tab_order'));
    if (Array.isArray(saved)) {
      const ordered = [...new Set(saved)].map((id) => rows.find((row) => row.dataset.view === id)).filter(Boolean);
      list.append(...ordered, ...rows.filter((row) => !ordered.includes(row)));
    }
  } catch { /* Keep the default order when saved preferences are unavailable. */ }

  function save(row) {
    const order = [...list.children];
    const label = row.querySelector('.nav-item').textContent.trim();
    status.textContent = label + ', position ' + (order.indexOf(row) + 1) + ' of ' + order.length + '.';
    try {
      localStorage.setItem('workspace_tab_order', JSON.stringify(order.map((item) => item.dataset.view)));
    } catch {
      status.textContent += ' This order could not be saved. It will reset when you reopen the app.';
    }
  }

  let drag = null;
  function finish(cancelled) {
    if (!drag) return;
    const { row, handle, original, moved, pointerId } = drag;
    drag = null;
    row.classList.remove('is-reordering');
    if (cancelled) list.append(...original);
    else if (moved) save(row);
    if (handle.hasPointerCapture(pointerId)) handle.releasePointerCapture(pointerId);
    handle.focus({ preventScroll: true });
  }

  rows.forEach((row) => {
    const handle = row.querySelector('.nav-reorder-handle');
    handle.addEventListener('pointerdown', (event) => {
      if (event.button !== 0 || drag) return;
      drag = { row, handle, original: [...list.children], pointerId: event.pointerId, startY: event.clientY, moved: false };
      handle.setPointerCapture(event.pointerId);
      handle.focus({ preventScroll: true });
      event.preventDefault();
    });
    handle.addEventListener('pointermove', (event) => {
      if (!drag || drag.handle !== handle || drag.pointerId !== event.pointerId) return;
      if (!drag.moved && Math.abs(event.clientY - drag.startY) < 5) return;
      drag.moved = true;
      row.classList.add('is-reordering');
      const next = [...list.children].find((item) => {
        if (item === row) return false;
        const rect = item.getBoundingClientRect();
        return event.clientY < rect.top + rect.height / 2;
      });
      if (row.nextElementSibling !== (next || null)) {
        list.insertBefore(row, next || null);
        // Moving the handle in the DOM releases pointer capture.
        handle.setPointerCapture(event.pointerId);
      }
    });
    handle.addEventListener('pointerup', (event) => {
      if (drag?.handle === handle && drag.pointerId === event.pointerId) finish(false);
    });
    handle.addEventListener('pointercancel', () => { if (drag?.handle === handle) finish(true); });
    handle.addEventListener('lostpointercapture', () => { if (drag?.handle === handle) finish(true); });
    handle.addEventListener('keydown', (event) => {
      if (drag || !['ArrowUp', 'ArrowDown'].includes(event.key)) return;
      event.preventDefault();
      const neighbor = event.key === 'ArrowUp' ? row.previousElementSibling : row.nextElementSibling;
      if (!neighbor) return;
      if (event.key === 'ArrowUp') neighbor.before(row);
      else neighbor.after(row);
      handle.focus({ preventScroll: true });
      save(row);
    });
  });
  document.addEventListener('keydown', (event) => {
    if (drag && event.key === 'Escape') { event.preventDefault(); finish(true); }
  });
})();

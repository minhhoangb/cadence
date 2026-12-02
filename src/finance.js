(() => {
  'use strict';
  const view = document.querySelector('.finance-view');
  if (!view) return;
  const status = document.getElementById('finance-status');
  const content = document.getElementById('finance-content');
  const retry = document.getElementById('finance-retry');
  let active = false, generation = 0, unsubscribe = null, route = 'overview', controller = null, ready = false;
  let mountedEpoch = null;
  const recovery = document.createElement('div'); recovery.className = 'finance-toolbar'; recovery.hidden = true; status.parentElement.after(recovery);
  function recoveryControls() {
    const requests = window.FinanceClient.getRetiredRequests?.() || [];
    const lastRestore = window.FinanceClient.getLastRestore?.(), safety = lastRestore?.databaseEpoch === window.FinanceClient.getDatabaseEpoch?.() ? lastRestore : null;
    recovery.replaceChildren(); recovery.hidden = !requests.length && !safety;
    if (safety) {
      const save = document.createElement('button'); save.type = 'button'; save.className = 'finance-button'; save.textContent = 'Download pre-restore safety backup';
      save.addEventListener('click', async () => { try { const r = await window.FinanceClient.query('finance.backup.read', { backupId: safety.backupId, kind: 'safety' }), blob = new Blob([window.FinanceDataTools.hexToBytes(r.result.dataHex)], { type: 'application/vnd.sqlite3' }), url = URL.createObjectURL(blob), a = document.createElement('a'); a.href = url; a.download = r.result.filename; document.body.append(a); a.click(); a.remove(); setTimeout(() => URL.revokeObjectURL(url), 1000); } catch (error) { status.textContent = error.message; } });
      recovery.append(save);
    }
    if (!requests.length) return;
    const note = document.createElement('p'); note.className = 'finance-caption'; note.textContent = requests.length + ' unresolved request(s) belong to the previous database. They cannot be replayed.';
    const download = document.createElement('button'); download.type = 'button'; download.className = 'finance-button'; download.textContent = 'Download previous requests';
    download.addEventListener('click', () => { const blob = new Blob([JSON.stringify(window.FinanceClient.getRetiredRequests(), null, 2)], { type: 'application/json' }), url = URL.createObjectURL(blob), a = document.createElement('a'); a.href = url; a.download = 'cadence-unresolved-previous-database.json'; a.click(); setTimeout(() => URL.revokeObjectURL(url), 1000); });
    const acknowledge = document.createElement('button'); acknowledge.type = 'button'; acknowledge.className = 'finance-button'; acknowledge.textContent = 'Acknowledge previous requests'; acknowledge.addEventListener('click', () => { window.FinanceClient.acknowledgeRetiredRequests(); recoveryControls(); });
    recovery.append(note, download, acknowledge);
  }
  async function refresh(action, hint) {
    if (!active || !ready) return;
    const token = ++generation; retry.hidden = true;
    if (!controller) {
      content.replaceChildren();
      controller = route === 'cashflow'
        ? window.FinanceCashflow.mount({ container: content, status, client: window.FinanceClient, navigate })
        : route === 'portfolio' ? window.FinancePortfolio.mount({ container: content, status, client: window.FinanceClient, navigate })
        : route === 'debts' ? window.FinanceDebts.mount({ container: content, status, client: window.FinanceClient, navigate })
        : route === 'budget' ? window.FinanceBudget.mount({ container: content, status, client: window.FinanceClient, navigate })
        : route === 'real-income' ? window.FinanceRealIncome.mount({ container: content, status, client: window.FinanceClient, navigate })
        : route === 'reports' ? window.FinanceReports.mount({ container: content, status, client: window.FinanceClient, navigate })
        : window.FinanceOverview.mount({ container: content, status, client: window.FinanceClient, mode: route, navigate });
    }
    const current = controller;
    try { await current.refresh(hint); if (active && token === generation) { mountedEpoch = window.FinanceClient.getDatabaseEpoch?.() || mountedEpoch; recoveryControls(); if (action) await current.openAction?.(action); } }
    catch (error) {
      if (!active || token !== generation) return;
      status.textContent = error.code === 'native_unavailable' ? 'Finance is available in the Cadence desktop app. Open the desktop app to continue.' : error.message || 'Finance could not load. Your data has been kept.';
      retry.hidden = false;
    }
  }
  function navigate(next, action) {
    if (controller?.canLeave?.() === false) { status.textContent = 'Finish or check the current save before leaving.'; return; }
    route = next; generation++; controller?.dispose(); controller = null; content.replaceChildren();
    view.querySelectorAll('[data-finance-view]').forEach(item => { if (item.dataset.financeView === route) item.setAttribute('aria-current', 'page'); else item.removeAttribute('aria-current'); });
    void refresh(action);
  }
  function activate() { active = true; if (!ready) return; if (!unsubscribe) unsubscribe = window.FinanceClient.subscribe(hint => {
    if (hint?.restoreCompleted) { recoveryControls(); return; }
    if (hint?.authoritative && hint.epochReplaced) {
      mountedEpoch = hint.databaseEpoch; generation++; controller?.dispose(); controller = null; content.replaceChildren(); recoveryControls();
      queueMicrotask(() => { if (active) void refresh().then(() => { if (active) status.textContent = 'Finance restored. Previous drafts and previews were invalidated. Unresolved old requests cannot be replayed.'; }); });
      return;
    }
    if (mountedEpoch && hint?.databaseEpoch && mountedEpoch !== hint.databaseEpoch) {
      // Events are hints. A delayed old event must not invalidate a new database's draft.
      void window.FinanceClient.query('finance.status').then(response => {
        if (!active) return;
        const replaced = mountedEpoch !== response.databaseEpoch;
        if (replaced) { mountedEpoch = response.databaseEpoch; generation++; controller?.dispose(); controller = null; content.replaceChildren(); }
        return refresh().then(() => { if (replaced && active) status.textContent = 'Finance restored. A safety backup was kept. Previous drafts, previews and requests belong to the old database.'; });
      }).catch(error => { status.textContent = error.message; retry.hidden = false; });
      return;
    }
    void refresh(undefined, hint);
  }); void refresh(); }
  function disposeView() { active = false; generation++; unsubscribe?.(); unsubscribe = null; controller?.dispose(); controller = null; }
  retry.addEventListener('click', () => { void refresh(); });
  view.querySelectorAll('[data-finance-view]').forEach(button => button.addEventListener('click', () => navigate(button.dataset.financeView)));
  window.FinanceWorkspace = Object.freeze({ activate, disposeView });
  function loaded() { ready = true; if (view.classList.contains('active')) activate(); }
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', loaded, { once: true }); else loaded();
})();

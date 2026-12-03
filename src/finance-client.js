(function (root) {
  'use strict';
  const failure = (code, message, extra = {}) => Object.assign(new Error(message), { code, ...extra });

  function createFinanceClient({ invoke, listen, timeoutMs = 15000 } = {}) {
    const uncertain = new Set();
    const pendingRequests = new Map();
    const listeners = new Set();
    let subscription = null;
    let databaseEpoch = null, epochGeneration = 0;
    let lastRestore = null;
    function observeEpoch(value) {
      if (typeof value !== 'string' || !value || value === databaseEpoch) return;
      const previousDatabaseEpoch = databaseEpoch; databaseEpoch = value; epochGeneration++;
      if (previousDatabaseEpoch) for (const fn of [...listeners]) {
        try { fn({ databaseEpoch, previousDatabaseEpoch, epochReplaced: true, authoritative: true }); } catch (error) { console.error('Finance listener failed', error); }
      }
    }
    const key = (epoch, id) => JSON.stringify([epoch, id]);

    async function send(command, request) {
      if (!invoke) throw failure('native_unavailable', 'Finance is available in the Cadence desktop app.');
      let timer;
      const startedEpoch = epochGeneration;
      const waitMs = ['finance.reports.get','finance.reports.generate','finance.export'].includes(request.method) ? Math.max(timeoutMs,120000) : timeoutMs;
      // A timeout ends the wait, not the native transaction. Never retry here.
      try {
        const response = await Promise.race([
          Promise.resolve().then(() => invoke(command, { request })),
          new Promise((_, reject) => { timer = setTimeout(() => reject(failure('timeout', 'Finance did not respond in time.')), waitMs); }),
        ]);
        if (!response || typeof response.ok !== 'boolean') throw failure('connection_lost', 'Finance returned an invalid response.');
        if (!response.ok) throw failure(response.error?.code || 'storage_error', response.error?.message || 'Finance could not complete the request.', { details: response.error?.details });
        if (startedEpoch !== epochGeneration && response.databaseEpoch && response.databaseEpoch !== databaseEpoch) throw failure('stale_database_epoch', 'Finance was restored while this request was running. Refresh Finance.');
        observeEpoch(response.databaseEpoch);
        return response;
      } finally { clearTimeout(timer); }
    }
    async function query(method, params = {}) {
      const response = await send('finance_query', { method, params });
      if (method === 'finance.requests.get' && response.databaseEpoch === params.expectedDatabaseEpoch
          && typeof response.result?.found === 'boolean') {
        uncertain.delete(key(params.expectedDatabaseEpoch, params.requestId));
        if (response.result.found) pendingRequests.delete(key(params.expectedDatabaseEpoch, params.requestId));
      }
      return response;
    }
    async function mutate(method, params, guards = {}) {
      const { expectedDatabaseEpoch, ifRevision, requestId } = guards;
      if (typeof expectedDatabaseEpoch !== 'string' || !expectedDatabaseEpoch || !Number.isSafeInteger(ifRevision) || ifRevision < 0
          || typeof requestId !== 'string' || !/^[\x20-\x7e]{1,128}$/.test(requestId)) {
        throw failure('invalid_params', 'Refresh Finance and provide the database epoch, revision and request ID.');
      }
      const identity = key(expectedDatabaseEpoch, requestId);
      if (databaseEpoch && expectedDatabaseEpoch !== databaseEpoch) throw failure('stale_database_epoch', 'Finance was restored. This draft belongs to the previous database.');
      if (uncertain.has(identity)) throw failure('reconciliation_required', 'Look up this request before retrying.', { requestId });
      const request = { method, params, expectedDatabaseEpoch, ifRevision, requestId };
      pendingRequests.set(identity, JSON.parse(JSON.stringify(request)));
      try {
        const result = await send('finance_mutate', request); pendingRequests.delete(identity);
        if (method === 'finance.backup.restore' && typeof result.result?.safetyBackupId === 'string') {
          lastRestore = { databaseEpoch: result.databaseEpoch, backupId: result.result.safetyBackupId };
          for (const fn of [...listeners]) { try { fn({ restoreCompleted: true, ...lastRestore }); } catch (error) { console.error('Finance listener failed', error); } }
        }
        return result;
      } catch (error) {
        if (['timeout', 'connection_lost', 'outcome_unknown'].includes(error?.code) || !error?.code) {
          uncertain.add(identity);
          throw failure('outcome_unknown', 'The result is unknown. Check this request before retrying.', { requestId });
        }
        if (error?.code !== 'stale_database_epoch') pendingRequests.delete(identity);
        throw error;
      }
    }
    function subscribe(listener) {
      listeners.add(listener);
      if (!subscription && listen) {
        const current = { unlisten: null };
        subscription = current;
        Promise.resolve().then(() => listen('finance-changed', event => {
          if (subscription === current) for (const fn of [...listeners]) {
            try { fn(event.payload); } catch (error) { console.error('Finance listener failed', error); }
          }
        })).then(unlisten => {
          if (subscription === current) current.unlisten = unlisten;
          else unlisten();
        }).catch(() => { if (subscription === current) subscription = null; });
      }
      return () => {
        listeners.delete(listener);
        if (!listeners.size && subscription) {
          const previous = subscription;
          subscription = null;
          previous.unlisten?.();
        }
      };
    }
    const getRetiredRequests = () => [...pendingRequests.values()].filter(r => databaseEpoch && r.expectedDatabaseEpoch !== databaseEpoch).map(r => JSON.parse(JSON.stringify(r)));
    function acknowledgeRetiredRequests() { for (const [identity, request] of pendingRequests) if (databaseEpoch && request.expectedDatabaseEpoch !== databaseEpoch) { pendingRequests.delete(identity); uncertain.delete(identity); } }
    async function connect(action, params = {}) {
      if (!invoke || !databaseEpoch) throw failure('native_unavailable', 'Open Finance in the desktop app first.');
      const expected = databaseEpoch;
      // Secret configuration has no request receipt, export or replay path.
      const response = await invoke('finance_connect', { action, params, expectedDatabaseEpoch: expected });
      if (!response?.ok) throw failure(response?.error?.code || 'connection_lost', response?.error?.message || 'Check integration status before trying again.');
      if (expected !== databaseEpoch) throw failure('stale_database_epoch', 'Finance was restored. Check integration status.');
      observeEpoch(response.databaseEpoch);
      return response;
    }
    return Object.freeze({ query, mutate, connect, subscribe, getDatabaseEpoch: () => databaseEpoch, getRetiredRequests, acknowledgeRetiredRequests, getLastRestore: () => lastRestore ? { ...lastRestore } : null });
  }
  if (typeof module !== 'undefined' && module.exports) module.exports = { createFinanceClient };
  if (root) {
    const invoke = root.__TAURI__?.core?.invoke || root.__TAURI_INTERNALS__?.invoke;
    root.FinanceClient = createFinanceClient({ invoke, listen: root.__TAURI__?.event?.listen });
  }
})(typeof window === 'undefined' ? null : window);

(() => {
  'use strict';
  const tauri = window.__TAURI__;
  if (!tauri?.core?.invoke || !tauri.event?.listen || !window.CadenceAgent) return;
  const initialized = window.CadenceFinanceAgent.ready.then(() => window.CadenceAgent.createAgent({ ...window.CadenceAgentAdapters, finance: { execute: (method, params) => tauri.core.invoke('finance_agent', { method, params }) } }));
  initialized.then(api => tauri.event.listen('agent-request', async event => {
    const { id, method, params } = event.payload;
    let response;
    try { const result = await api.execute(method, params); response = method.startsWith('finance.') ? result : { ok: true, result }; }
    catch (cause) { response = { ok: false, error: { code: cause.code || 'internal_error', message: cause.message } }; }
    tauri.core.invoke('agent_reply', { id, response }).catch(error => console.error('Agent reply failed:', error));
  })).then(() => tauri.core.invoke('agent_ready')).catch(() => console.error('Agent bridge unavailable.'));
})();

(() => {
  'use strict';
  const tauri = window.__TAURI__;
  if (!tauri?.core?.invoke || !tauri.event?.listen || !window.NhipAgent) return;
  const api = window.NhipAgent.createAgent(window.NhipAgentAdapters);
  tauri.event.listen('agent-request', event => {
    const { id, method, params } = event.payload;
    let response;
    try { response = { ok: true, result: api.execute(method, params) }; }
    catch (cause) { response = { ok: false, error: { code: cause.code || 'internal_error', message: cause.message } }; }
    tauri.core.invoke('agent_reply', { id, response }).catch(error => console.error('Agent reply failed:', error));
  }).then(() => tauri.core.invoke('agent_ready')).catch(error => console.error('Agent bridge failed:', error));
})();

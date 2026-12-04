((root) => {
  'use strict';
  const commonJS = typeof module !== 'undefined' && module.exports;
  const schemas = commonJS ? require('./finance-agent-catalog.json') : {};
  const catalog = {};
  function install(value) { Object.assign(schemas, value); for (const [name, schema] of Object.entries(schemas)) catalog[name] = Object.keys(schema.params); }
  const ready = commonJS ? (install(schemas), Promise.resolve()) : fetch('finance-agent-catalog.json').then(r => { if (!r.ok) throw Error('Finance catalog unavailable.'); return r.json(); }).then(install);
  const invalid = () => { throw Object.assign(Error('Invalid or unknown Finance parameters. Use help --method METHOD; financial values must be strings.'), { code: 'invalid_params' }); };
  function validate(method, params, required = true) {
    const s = schemas[method];
    if (!s) throw Object.assign(Error('Unknown Finance method. Use help.'), { code: 'method_not_found' });
    if (!params || typeof params !== 'object' || Array.isArray(params)) invalid();
    if (required && s.required.some(k => !Object.hasOwn(params, k))) invalid();
    for (const [k, v] of Object.entries(params)) {
      const t = s.params[k];
      if (!t || !(v === null && t.endsWith('?') || ({ string: typeof v === 'string', integer: Number.isSafeInteger(v), boolean: typeof v === 'boolean', array: Array.isArray(v), object: v !== null && typeof v === 'object' && !Array.isArray(v) })[t.replace('?', '')])) invalid();
      if ((k === 'ifRevision' || /^(offset|costOffset|sourceOffset)$/.test(k)) && (v < 0 || v > (k === 'ifRevision' ? Number.MAX_SAFE_INTEGER : 4294967295))) invalid();
      if (/^(limit|costLimit|sourceLimit)$/.test(k) && (v < 1 || v > 100)) invalid();
    }
    if (params.fields && (!s.fields || params.fields.some(k => typeof k !== 'string' || !s.fields.includes(k)))) invalid();
    if (s.kind === 'mutation' && required && (!params.expectedDatabaseEpoch || !/^[\x20-\x7e]{1,128}$/.test(params.requestId))) invalid();
    return s;
  }
  function help(method) { const s = schemas[method]; return { method, ...s, params: catalog[method], types: s.params, recovery: 'On unknown outcome, use finance.requests.get with the original epoch and requestId before explicitly retrying the unchanged request.' }; }
  const api = { schemas, catalog, ready, validate, help };
  if (commonJS) module.exports = api; else root.CadenceFinanceAgent = api;
})(typeof window === 'undefined' ? globalThis : window);

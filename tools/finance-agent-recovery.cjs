'use strict';
const fs = require('node:fs'), path = require('node:path'), crypto = require('node:crypto');
const { schemas } = require('../src/finance-agent.js');
const fail = (code, message, p = {}) => Object.assign(Error(message), { code, requestId: p.requestId, expectedDatabaseEpoch: p.expectedDatabaseEpoch });
const canonical = v => Array.isArray(v) ? v.map(canonical) : v && typeof v === 'object' ? Object.fromEntries(Object.keys(v).sort().map(k => [k, canonical(v[k])])) : v;
const digest = v => crypto.createHash('sha256').update(JSON.stringify(canonical(v))).digest('hex');
const unknown = new Set(['timeout', 'connection_lost', 'outcome_unknown', 'protocol_error', 'response_too_large']);
async function financeRequest(endpointFile, method, params, send) {
  const mutation = schemas[method]?.kind === 'mutation', lookup = method === 'finance.requests.get';
  if (!mutation && !lookup) return send();
  const dir = path.join(path.dirname(path.resolve(endpointFile)), 'finance-agent-pending');
  const file = path.join(dir, digest(params.requestId) + '.json'), lock = file + '.lock';
  const read = () => {
    try { const s = JSON.parse(fs.readFileSync(file, 'utf8')); if (typeof s.epoch !== 'string' || typeof s.digest !== 'string' || typeof s.checked !== 'boolean' || typeof s.generation !== 'string') throw Error(); return s; }
    catch (e) { if (e.code === 'ENOENT') return null; throw fail('recovery_state_invalid', 'Pending Finance recovery state is unreadable. Look up its native receipt; writes remain blocked.', params); }
  };
  // Atomic, fsynced registration precedes sending. Short exclusive locks serialize
  // transitions across CLI processes; no lock is held during network I/O.
  const transition = action => {
    let fd;
    try { fs.mkdirSync(dir, { recursive: true }); fd = fs.openSync(lock, 'wx'); }
    catch (e) { throw fail(e.code === 'EEXIST' ? 'recovery_busy' : 'storage_error', 'Finance recovery state is busy or unavailable. Look up the native receipt before retrying.', params); }
    try { return action(); } finally { fs.closeSync(fd); fs.unlinkSync(lock); }
  };
  const save = s => {
    const temp = file + '.' + crypto.randomUUID(); let fd;
    try { fd = fs.openSync(temp, 'wx'); fs.writeFileSync(fd, JSON.stringify(s)); fs.fsyncSync(fd); fs.closeSync(fd); fd = undefined; fs.renameSync(temp, file); }
    catch { throw fail('storage_error', 'Could not preserve Finance recovery state. Look up the native receipt; no automatic retry is allowed.', params); }
    finally { if (fd !== undefined) fs.closeSync(fd); if (fs.existsSync(temp)) fs.unlinkSync(temp); }
  };
  let observed;
  if (mutation) {
    observed = transition(() => {
      const s = read(), signature = digest({ method, params });
      if (s && (s.epoch !== params.expectedDatabaseEpoch || s.retired)) throw fail('stale_database_epoch', 'This unresolved action belongs to a replaced database. Reconcile it; do not replay with new guards.', params);
      if (s && s.digest !== signature) throw fail('duplicate_request', 'Keep the original method, payload, epoch, revision and request ID during recovery.', params);
      if (s && !s.checked) throw fail('reconciliation_required', 'Look up finance.requests.get with the original epoch and requestId before explicitly retrying.', params);
      const next = { epoch: params.expectedDatabaseEpoch, digest: signature, checked: false, generation: crypto.randomUUID() }; save(next); return next;
    });
  } else {
    // Local damage/contended transitions must never prevent authoritative read-only lookup.
    try { observed = transition(read); } catch { observed = null; }
  }
  const finish = action => transition(() => {
    const current = read();
    if (!observed || !current || current.generation !== observed.generation || current.epoch !== observed.epoch || current.retired) return;
    action(current);
  });
  try {
    const response = await send();
    if (mutation) {
      if (!response || typeof response.ok !== 'boolean' || !response.ok && (!response.error?.code || unknown.has(response.error.code))
          || response.ok && (response.databaseEpoch !== params.expectedDatabaseEpoch || !Number.isSafeInteger(response.financeRevision) || !Number.isSafeInteger(response.marketRevision) || !Object.hasOwn(response, 'result'))) throw fail('outcome_unknown', 'Finance returned no reliable commit result. Look up finance.requests.get; use --summary true for a large receipt.', params);
      finish(current => { if (response.error?.code === 'stale_database_epoch') save({ ...current, retired: true, checked: false }); else fs.unlinkSync(file); });
    } else if (response.ok && response.databaseEpoch === params.expectedDatabaseEpoch && observed?.epoch === params.expectedDatabaseEpoch && typeof response.result?.found === 'boolean') {
      try { finish(current => { if (response.result.found) fs.unlinkSync(file); else save({ ...current, checked: true }); }); }
      catch { /* Native receipts stay readable when local recovery state cannot advance. */ }
    }
    return response;
  } catch (e) {
    if (mutation && e.code === 'unavailable') { finish(() => fs.unlinkSync(file)); throw e; }
    if (mutation) throw fail('outcome_unknown', 'The Finance result is unknown. Look up finance.requests.get before explicitly retrying the unchanged request; use --summary true for a large receipt.', params);
    throw e;
  }
}
module.exports = { financeRequest };

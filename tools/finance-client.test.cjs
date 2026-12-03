const assert = require('node:assert/strict');
const { test } = require('node:test');
const { createFinanceClient } = require('../src/finance-client.js');

const options = { expectedDatabaseEpoch: 'db-A', ifRevision: 0, requestId: 'request-A' };
const response = { ok: true, databaseEpoch: 'db-A', financeRevision: 1, marketRevision: 0, result: { amount: '9007199254740993', quantity: '0.00000001' } };

test('money and quantities cross IPC as exact strings and native errors retain their code', async () => {
  const calls = [];
  const client = createFinanceClient({ invoke: async (command, args) => { calls.push({ command, args }); return response; } });
  const result = await client.mutate('finance.cashflow.create', { amount: '9007199254740993', quantity: '0.00000001' }, options);
  assert.equal(result.result.amount, '9007199254740993');
  assert.equal(calls[0].command, 'finance_mutate');
  assert.deepEqual(calls[0].args.request, { method: 'finance.cashflow.create', params: { amount: '9007199254740993', quantity: '0.00000001' }, ...options });
  const stale = createFinanceClient({ invoke: async () => ({ ok: false, error: { code: 'stale_database_epoch', message: 'Refresh Finance' } }) });
  await assert.rejects(stale.mutate('finance.settings.update', {}, options), { code: 'stale_database_epoch' });
});

test('a timed out mutation is sent once and requires receipt lookup before explicit retry', async () => {
  const calls = [];
  const client = createFinanceClient({ timeoutMs: 10, invoke: (command, args) => {
    calls.push({ command, args });
    if (command === 'finance_mutate') return new Promise(() => {});
    return Promise.resolve({ ...response, result: { found: true, response } });
  } });
  await assert.rejects(client.mutate('finance.settings.update', { displayName: 'A' }, options), { code: 'outcome_unknown', requestId: 'request-A' });
  assert.equal(calls.length, 1);
  await assert.rejects(client.mutate('finance.settings.update', { displayName: 'A' }, options), { code: 'reconciliation_required' });
  assert.equal(calls.length, 1);
  const receipt = await client.query('finance.requests.get', { requestId: 'request-A', expectedDatabaseEpoch: 'db-A' });
  assert.equal(receipt.result.response.result.amount, '9007199254740993');
  assert.equal(calls.length, 2);
  await assert.rejects(client.mutate('finance.settings.update', { displayName: 'A' }, options), { code: 'outcome_unknown' });
  assert.equal(calls.length, 3);
});

test('failed receipt lookup cannot unlock retry, and old-epoch errors never retry', async () => {
  let calls = 0;
  const client = createFinanceClient({ timeoutMs: 5, invoke: async (command) => {
    calls++;
    if (command === 'finance_mutate') return new Promise(() => {});
    return { ok: false, error: { code: 'stale_database_epoch', message: 'Old database' } };
  } });
  await assert.rejects(client.mutate('finance.settings.update', {}, options), { code: 'outcome_unknown' });
  await assert.rejects(client.query('finance.requests.get', { requestId: 'request-A', expectedDatabaseEpoch: 'db-A' }), { code: 'stale_database_epoch' });
  await assert.rejects(client.mutate('finance.settings.update', {}, options), { code: 'reconciliation_required' });
  assert.equal(calls, 2);
});

test('an unknown native outcome also requires reconciliation before retry', async () => {
  let calls = 0;
  const client = createFinanceClient({ invoke: async () => {
    calls++;
    return { ok: false, error: { code: 'outcome_unknown', message: 'Worker stopped after dispatch' } };
  } });
  await assert.rejects(client.mutate('finance.settings.update', {}, options), { code: 'outcome_unknown', requestId: 'request-A' });
  await assert.rejects(client.mutate('finance.settings.update', {}, options), { code: 'reconciliation_required' });
  assert.equal(calls, 1);
});

test('preview has explicit native-unavailable error and invalid guards never invoke', async () => {
  await assert.rejects(createFinanceClient().query('finance.status'), { code: 'native_unavailable' });
  let calls = 0;
  const client = createFinanceClient({ invoke: async () => { calls++; return response; } });
  await assert.rejects(client.mutate('finance.settings.update', {}, { ...options, expectedDatabaseEpoch: '' }), { code: 'invalid_params' });
  await assert.rejects(client.mutate('finance.settings.update', {}, { ...options, ifRevision: Number.MAX_SAFE_INTEGER + 1 }), { code: 'invalid_params' });
  await assert.rejects(client.mutate('finance.settings.update', {}, { ...options, requestId: 'é' }), { code: 'invalid_params' });
  await assert.rejects(client.mutate('finance.settings.update', {}, { ...options, requestId: 'line\nbreak' }), { code: 'invalid_params' });
  await assert.rejects(client.mutate('finance.settings.update', {}, { ...options, requestId: 'tail\n' }), { code: 'invalid_params' });
  assert.equal(calls, 0);
  await client.mutate('finance.settings.update', {}, { ...options, requestId: 'action 1' });
  assert.equal(calls, 1);
});

test('subscription disposes late native listeners and reconnects with a fresh WebView consumer', async () => {
  let resolveListen, callback, listening = 0, detached = 0;
  const client = createFinanceClient({ listen: (name, fn) => {
    assert.equal(name, 'finance-changed'); callback = fn; listening++;
    return new Promise(resolve => { resolveListen = resolve; });
  } });
  const seen = [];
  const off = client.subscribe(event => seen.push(event));
  await Promise.resolve();
  callback({ payload: { financeRevision: 2 } });
  assert.deepEqual(seen, [{ financeRevision: 2 }]);
  off();
  resolveListen(() => detached++);
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(detached, 1);
  const offAgain = client.subscribe(event => seen.push(event));
  await Promise.resolve();
  assert.equal(listening, 2);
  resolveListen(() => detached++);
  await new Promise(resolve => setImmediate(resolve));
  offAgain();
  assert.equal(detached, 2);
});

test('a restored epoch rejects an old draft before dispatch', async () => {
  let callback, writes = 0;
  const client = createFinanceClient({ invoke: async command => { if (command === 'finance_mutate') writes++; return {ok:true,databaseEpoch:'db-new',financeRevision:1,marketRevision:0,result:{}}; }, listen: async (_,fn) => { callback=fn; return ()=>{}; } });
  client.subscribe(()=>{}); await new Promise(resolve=>setImmediate(resolve));
  await client.query('finance.status'); callback({payload:{databaseEpoch:'db-new',financeRevision:1}});
  await assert.rejects(client.mutate('finance.settings.update',{},options), {code:'stale_database_epoch'});
  assert.equal(writes,0); assert.equal(client.getDatabaseEpoch(),'db-new');
  callback({payload:{databaseEpoch:'db-old',financeRevision:999}});
  assert.equal(client.getDatabaseEpoch(),'db-new','change hints cannot replace the epoch of a verified response');
});

test('unknown requests survive epoch replacement for download without replay', async () => {
  let epoch='db-A',writes=0;
  const client=createFinanceClient({timeoutMs:5,invoke:async command=>{
    if(command==='finance_mutate'){writes++;return new Promise(()=>{});}
    return{ok:true,databaseEpoch:epoch,financeRevision:1,marketRevision:0,result:{}};
  }});
  await client.query('finance.status');
  await assert.rejects(client.mutate('finance.settings.update',{displayName:'Draft'},options),{code:'outcome_unknown'});
  epoch='db-B';await client.query('finance.status');
  assert.deepEqual(client.getRetiredRequests(),[{method:'finance.settings.update',params:{displayName:'Draft'},...options}]);
  await assert.rejects(client.mutate('finance.settings.update',{displayName:'Draft'},options),{code:'stale_database_epoch'});assert.equal(writes,1);
  client.acknowledgeRetiredRequests();assert.deepEqual(client.getRetiredRequests(),[]);
});

test('an authoritative epoch transition notifies consumers before query continuation without a native hint',async()=>{
 let epoch='db-A';const client=createFinanceClient({invoke:async()=>({ok:true,databaseEpoch:epoch,financeRevision:1,marketRevision:0,result:{}})});await client.query('finance.status');let notified=false;
 client.subscribe(event=>{if(event.authoritative&&event.epochReplaced&&event.databaseEpoch==='db-B')notified=true;});epoch='db-B';await client.query('finance.status');assert.equal(notified,true,'old controllers must be invalidated synchronously before accepting a new response');
});

test('successful restore preserves a safety download receipt after epoch invalidation',async()=>{
 const client=createFinanceClient({invoke:async command=>command==='finance_query'?{ok:true,databaseEpoch:'db-A',financeRevision:0,marketRevision:0,result:{}}:{ok:true,databaseEpoch:'db-B',financeRevision:1,marketRevision:0,result:{restored:true,safetyBackupId:'abc'}}});await client.query('finance.status');const events=[];client.subscribe(e=>events.push(e));await client.mutate('finance.backup.restore',{dataHex:'00',previewToken:'preview'},options);assert.equal(events[0].authoritative,true);assert.equal(events.at(-1).restoreCompleted,true);assert.deepEqual(client.getLastRestore(),{databaseEpoch:'db-B',backupId:'abc'});
});
test('complete reports and archives have time to finish without automatic retry',async()=>{
 let calls=0;const client=createFinanceClient({timeoutMs:5,invoke:async()=>{calls++;await new Promise(r=>setTimeout(r,20));return{ok:true,databaseEpoch:'db-A',financeRevision:1,marketRevision:0,result:{sourceEvents:[{id:'last'}]}};}});
 const response=await client.query('finance.reports.get');assert.equal(response.result.sourceEvents[0].id,'last');assert.equal(calls,1);
});

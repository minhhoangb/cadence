'use strict';
const assert = require('node:assert/strict');
const { test } = require('node:test');
const { createAgent, catalog } = require('../src/agent-api.js');
const { parseArgs } = require('./cadence-agent.cjs');

test('Finance catalog is available offline, has native guards and excludes privileged operations', () => {
  const api = createAgent({});
  for (const method of ['finance.status', 'finance.accounts.list', 'finance.accounts.get', 'finance.cashflow.create', 'finance.cashflow.update', 'finance.cashflow.void', 'finance.budget.assign', 'finance.assets.create', 'finance.trades.preview', 'finance.debts.pay', 'finance.goals.save', 'finance.realIncome.saveReview', 'finance.reports.generate', 'finance.requests.get']) {
    assert.ok(Object.hasOwn(catalog, method), method);
    const help = api.execute('help', { method });
    assert.equal(help.method, method);
    if (method === 'finance.cashflow.create') for (const key of ['expectedDatabaseEpoch', 'ifRevision', 'requestId']) assert.ok(help.params.includes(key));
  }
  for (const method of ['finance.connect', 'finance.settings.update', 'finance.backup.restore', 'finance.import.commit', 'finance.export', 'finance.market.configure', 'finance.telegram.status', 'finance.native.invoke']) assert.ok(!Object.hasOwn(catalog, method), method);
});

test('Finance flags convert only declared transport types and retain exact financial strings', () => {
  const parsed = parseArgs(['finance.cashflow.create', '--amount', '9007199254740993', '--kind', 'expense', '--accountId', 'account-default', '--date', '2026-12-01', '--expectedDatabaseEpoch', 'qa-epoch', '--ifRevision', '3', '--requestId', 'qa-action']);
  assert.equal(parsed.params.amount, '9007199254740993'); assert.equal(parsed.params.ifRevision, 3);
  assert.deepEqual(parseArgs(['finance.trades.create', '--assetId', 'a', '--kind', 'opening', '--date', '2026-12-01', '--quantity', '0.00000001', '--price', '9007199254740993', '--external', 'true']).params.external, true);
  assert.throws(() => parseArgs(['finance.cashflow.list', '--limit', '9007199254740993']), /integer|limit/i);
});

test('Finance adapter passes exact params/guards to native without using workspace storage', async () => {
  let seen;
  const api = createAgent({ finance: { execute: async (method, params) => { seen = { method, params }; return { ok: true, databaseEpoch: 'qa-epoch', financeRevision: 7, marketRevision: 2, result: { amount: params.amount } }; } } });
  const p = { kind: 'expense', accountId: 'account-default', amount: '9007199254740993', date: '2026-12-01', note: 'Cà phê\nDòng hai', expectedDatabaseEpoch: 'qa-epoch', ifRevision: 6, requestId: 'qa-stable' };
  const r = await api.execute('finance.cashflow.create', p);
  assert.deepEqual(seen, { method: 'finance.cashflow.create', params: p }); assert.equal(r.result.amount, p.amount); assert.equal(r.financeRevision, 7); assert.equal(r.revision, undefined);
  assert.throws(() => api.execute('finance.cashflow.create', { ...p, token: 'do-not-echo' }), e => e.code === 'invalid_params' && !e.message.includes('do-not-echo'));
});

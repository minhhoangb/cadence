const { test } = require('node:test');
const assert = require('node:assert/strict');
const F = require('../src/finance-overview.js');
test('goal percentage inputs preserve decimal strings without floating point money', () => {
  assert.equal(F.percentToDecimal('4.5'), '0.045');
  assert.equal(F.percentToDecimal('-50'), '-0.5');
  assert.equal(F.decimalToPercent('0.045'), '4.5');
  assert.equal(F.decimalToPercent('-0.00000001'), '-0.000001');
  assert.equal(F.formatPercent('-0.1'), '-10%');
  assert.equal(F.formatPercent('2'), '200%');
  assert.equal(F.formatPercent(null), 'N/A');
  for (const n of ['', '1e3', '4,5', 'NaN']) assert.throws(() => F.percentToDecimal(n));
});
test('goal form keeps exact VND, fixed target choice and unique eligible accounts', () => {
  const p = F.goalPayload({ monthlySpending: '9007199254740993', baselineDate: '2026-11-30', targetMode: 'year', targetYear: '2046', inflation: '4.5', withdrawalRate: '4', expectedReturn: '0', monthlyContribution: '1000000', eligibleAccountIds: ['a'] });
  assert.equal(p.monthlySpending, '9007199254740993');
  assert.equal(p.inflation, '0.045');assert.equal(p.expectedReturn, '0');
  assert.equal(p.targetYear, 2046);assert(!('targetDate' in p));
  assert.deepEqual(p.eligibleAccountIds, ['a']);
  assert.throws(() => F.goalPayload({ ...p, monthlySpending: '-1' }));
});

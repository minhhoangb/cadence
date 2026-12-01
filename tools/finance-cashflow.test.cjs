const { test } = require('node:test');
const assert = require('node:assert/strict');
const F = require('../src/finance-cashflow.js');
test('VND input and formatting preserve integers beyond Number precision', () => {
  assert.equal(F.parseAmount(' 009007199254740993 '), '9007199254740993');
  assert.equal(F.formatMoney('9007199254740993'), '9,007,199,254,740,993 ₫');
  assert.equal(F.formatMoney('-1000'), '-1,000 ₫');
  assert.equal(F.parseAmount('-9223372036854775808'), '-9223372036854775808');
  for (const value of ['', '1.200', '1,200', '1e3', '9223372036854775808', '-9223372036854775809']) assert.throws(() => F.parseAmount(value));
});
test('split validation rejects missing categories, zero lines and mismatched totals', () => {
  assert.deepEqual(F.validateSplits('100', [{ categoryId: 'food', amount: '60' }, { categoryId: 'fees', amount: '40' }]), [{ categoryId: 'food', amount: '60' }, { categoryId: 'fees', amount: '40' }]);
  assert.throws(() => F.validateSplits('100', [{ categoryId: 'food', amount: '90' }]));
  assert.throws(() => F.validateSplits('100', [{ categoryId: '', amount: '100' }]));
  assert.throws(() => F.validateSplits('100', [{ categoryId: 'food', amount: '0' }]));
});
test('month filters use Gregorian boundaries and fixed Vietnam business date', () => {
  assert.deepEqual(F.monthRange('2026-02'), { from: '2026-02-01', to: '2026-02-28' });
  assert.deepEqual(F.monthRange('2028-02'), { from: '2028-02-01', to: '2028-02-29' });
  assert.deepEqual(F.monthRange('0001-01'), { from: '0001-01-01', to: '0001-01-31' });
  assert.equal(F.businessDate(new Date('2026-12-31T18:00:00Z')), '2027-01-01');
  assert.throws(() => F.monthRange('2026-13'));
});

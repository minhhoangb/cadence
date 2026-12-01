const {test}=require('node:test');const assert=require('node:assert/strict');
const F=require('../src/finance-debts.js');
test('debt payment keeps principal, interest and fee exact and separate',()=>{
 const p=F.paymentPayload({debtId:'d',date:'2026-01-01',principal:'9007199254740993',interest:'100000',fee:'5000',categoryId:'c'});
 assert.equal(p.principal,'9007199254740993');assert.equal(p.interest,'100000');assert.equal(p.fee,'5000');assert.equal(p.accountId,'account-default');
 assert.throws(()=>F.paymentPayload({...p,principal:'-1'}));assert.throws(()=>F.paymentPayload({...p,principal:'0',interest:'0',fee:'0'}));
});
test('debt terms use explicit decimal assumptions and calendar without float money',()=>{
 assert.deepEqual(F.termsPayload({annualRate:'0.12',months:'12',method:'pmt',firstDueDate:'2024-02-29',feePerPeriod:'1000'}),{annualRate:'0.12',months:12,method:'pmt',firstDueDate:'2024-02-29',customPayment:'0',feePerPeriod:'1000'});
 assert.throws(()=>F.termsPayload({annualRate:'12%',months:'12',method:'pmt',firstDueDate:'2024-01-31'}));
 assert.throws(()=>F.termsPayload({annualRate:'0',months:'0',method:'pmt',firstDueDate:'2024-01-31'}));
 assert.equal(F.nextMonth('2024-01-31'),'2024-02-29');assert.equal(F.nextMonth('2023-01-31'),'2023-02-28');
});

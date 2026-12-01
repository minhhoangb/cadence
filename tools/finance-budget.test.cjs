const { test }=require('node:test');const assert=require('node:assert/strict');const B=require('../src/finance-budget.js');
test('budget months cross years and respect the supported calendar without date timezone drift',()=>{
 assert.equal(B.shiftMonth('2026-12',1),'2027-01');assert.equal(B.shiftMonth('2026-01',-1),'2025-12');assert.equal(B.shiftMonth('0001-01',0),'0001-01');assert.throws(()=>B.shiftMonth('0001-01',-1));assert.throws(()=>B.shiftMonth('9999-12',1));assert.throws(()=>B.shiftMonth('2026-13',1));
});
test('budget inline input and percent plans keep exact strings and reject ambiguous currency',()=>{
 assert.equal(B.assignment('9007199254740993'),'9007199254740993');assert.equal(B.assignment('-200000'),'-200000');assert.throws(()=>B.assignment('2,000,000'));
 assert.deepEqual(B.allocationPlan('2026-12','101',[{categoryId:'a',percent:'50.00'},{categoryId:'b',percent:'50'}]),{month:'2026-12',amount:'101',weights:[{categoryId:'a',percent:'50'},{categoryId:'b',percent:'50'}]});
 assert.throws(()=>B.allocationPlan('2026-12','-1',[{categoryId:'a',percent:'100'}]));assert.throws(()=>B.allocationPlan('2026-12','1',[{categoryId:'a',percent:'1e2'}]));
});

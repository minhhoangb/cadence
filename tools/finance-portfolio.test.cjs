const {test}=require('node:test');const assert=require('node:assert/strict');
const F=require('../src/finance-portfolio.js');
test('investment payload keeps crypto, FX and exact VND without number conversion',()=>{
 const p=F.tradePayload({assetId:'btc',kind:'buy',date:'2026-01-01',accountId:'a',quantity:'0.00000001',price:'9007199254740993',fee:'1000',tax:'0',currency:'USD',fx:'25000',fxSource:'Receipt',categoryId:'invest',note:'Exact'});
 assert.equal(p.quantity,'0.00000001');assert.equal(p.price,'9007199254740993');assert.equal(p.fee,'1000');assert.equal(p.fx,'25000');
 assert.throws(()=>F.tradePayload({...p,quantity:'1e-8'}));assert.throws(()=>F.tradePayload({...p,fx:''}));
 const d=F.tradePayload({assetId:'a',kind:'dividend',date:'2026-01-01',amount:'100000',accountId:'a'});assert.equal(d.amount,'100000');assert(!('quantity' in d));
});
test('allocation aggregates exact values and keeps missing valuations visible',()=>{
 const rows=F.allocation([{kind:'stocks',layer:'Growth',marketValue:'9007199254740993'},{kind:'stocks',layer:'Income',marketValue:'7'},{kind:'crypto',layer:'Speculation',marketValue:null}], 'kind','10');
 assert.deepEqual(rows,[{name:'Cash',amount:'10',missing:0},{name:'stocks',amount:'9007199254741000',missing:0},{name:'crypto',amount:'0',missing:1}]);
 assert.deepEqual(F.plotValues(['-100','0','100']),[0,0.5,1]);assert.deepEqual(F.plotValues(['0','0']),[0.5,0.5]);
});

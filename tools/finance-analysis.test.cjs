const {test}=require('node:test');
const assert=require('node:assert/strict');
let F;try{F=require('../src/finance-real-income.js');}catch{F={};}
test('real income profile keeps exact money and explicit optional assumptions',()=>{
 assert.equal(typeof F.profilePayload,'function');
 const p=F.profilePayload({effectiveMonth:'2024-01',salary:'40000000',hoursPerWeek:'40',extraHoursMonth:'20',expectedAge:'76',freeTimeRatio:'0.5',fixedHoursDaily:'8',age:''});
 assert.equal(p.salary,'40000000');assert.equal(p.hoursPerWeek,'40');assert.equal(p.age,undefined);
 assert.throws(()=>F.profilePayload({...p,hoursPerWeek:'-1'}));
 assert.throws(()=>F.profilePayload({...p,freeTimeRatio:'2'}));
});
test('real income linked cost and review never send independently editable actual money',()=>{
 assert.equal(typeof F.costPayload,'function');
 const c=F.costPayload({month:'2024-01',itemKey:'commute',name:'Bus',group:'commute',mode:'linked',splitLineId:'line',amount:'999',extraHours:'20'});
 assert.equal(c.amount,undefined);assert.equal(c.splitLineId,'line');
 const r=F.reviewPayload({mode:'linked',splitLineId:'line',amount:'999',valueGroup:'essentials',satisfaction:'unanswered',alignment:'neutral',afterFi:'no'});
 assert.equal(r.amount,undefined);assert.equal(r.satisfaction,'unanswered');assert.equal(r.alignment,'neutral');
 assert.throws(()=>F.reviewPayload({...r,satisfaction:'maybe'}));
 assert.equal(F.reviewPayload({...r,mode:'simulation',date:'2024-01-01',name:'Book',amount:'9007199254740993'}).amount,'9007199254740993');
});
test('cashflow split validation preserves explicit predecessor identity for work costs and reviews',()=>{
 const C=require('../src/finance-cashflow.js');
 assert.deepEqual(C.validateSplits('100',[{id:'original-line',categoryId:'c',amount:'100'}]),[{id:'original-line',categoryId:'c',amount:'100'}]);
});
test('real income screen exposes the shared Finance mount lifecycle',()=>{assert.equal(typeof F.mount,'function');});

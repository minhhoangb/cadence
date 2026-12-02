'use strict';
const { test } = require('node:test'), assert=require('node:assert/strict'), fs=require('node:fs'),path=require('node:path'),os=require('node:os'),crypto=require('node:crypto');
const { financeRequest }=require('./finance-agent-recovery.cjs');
const p={expectedDatabaseEpoch:'E1',ifRevision:0,requestId:'stable-qa',kind:'expense',accountId:'account-default',amount:'1',date:'2026-01-01'};
const unknown=()=>Promise.reject(Object.assign(Error('fixture lost response'),{code:'timeout'}));
function fixture(){const dir=fs.mkdtempSync(path.join(os.tmpdir(),'cadence-f9-recovery-'));return {file:path.join(dir,'agent.json'),cleanup:()=>fs.rmSync(dir,{recursive:true,force:true}),dir};}
const lookup=(epoch,found)=>({ok:true,databaseEpoch:epoch,financeRevision:0,marketRevision:0,result:{found}});
test('stale epoch retires an uncertain action after lookup rather than allowing new guards',async()=>{const f=fixture();try{
 await assert.rejects(financeRequest(f.file,'finance.cashflow.create',p,unknown),{code:'outcome_unknown'});
 await financeRequest(f.file,'finance.requests.get',{requestId:p.requestId,expectedDatabaseEpoch:'E1'},async()=>lookup('E1',false));
 await financeRequest(f.file,'finance.cashflow.create',p,async()=>({ok:false,error:{code:'stale_database_epoch',message:'restored'}}));
 let sent=false;await assert.rejects(financeRequest(f.file,'finance.cashflow.create',{...p,expectedDatabaseEpoch:'E2'},async()=>{sent=true;return lookup('E2',false);}),{code:'stale_database_epoch'});assert.equal(sent,false);
}finally{f.cleanup();}});
for(const delayedFound of [true,false])test('delayed old-epoch lookup cannot clear or unlock a newer uncertain attempt: '+delayedFound,async()=>{const f=fixture();try{
 await assert.rejects(financeRequest(f.file,'finance.cashflow.create',p,unknown),{code:'outcome_unknown'});
 let release;const delayed=financeRequest(f.file,'finance.requests.get',{requestId:p.requestId,expectedDatabaseEpoch:'E1'},()=>new Promise(r=>release=r));
 await financeRequest(f.file,'finance.requests.get',{requestId:p.requestId,expectedDatabaseEpoch:'E1'},async()=>lookup('E1',true));
 const next={...p,expectedDatabaseEpoch:'E2'};await assert.rejects(financeRequest(f.file,'finance.cashflow.create',next,unknown),{code:'outcome_unknown'});
 release(lookup('E1',delayedFound));await delayed;
 let sent=false;await assert.rejects(financeRequest(f.file,'finance.cashflow.create',{...next,amount:'2'},async()=>{sent=true;return lookup('E2',false);}),{code:'duplicate_request'});assert.equal(sent,false);
 await assert.rejects(financeRequest(f.file,'finance.cashflow.create',next,unknown),{code:'reconciliation_required'});
}finally{f.cleanup();}});
test('a torn local marker cannot prevent a read-only native receipt lookup',async()=>{const f=fixture();try{
 const dir=path.join(f.dir,'finance-agent-pending');fs.mkdirSync(dir);const key=crypto.createHash('sha256').update(JSON.stringify(p.requestId)).digest('hex');fs.writeFileSync(path.join(dir,key+'.json'),'');let read=false;
 const r=await financeRequest(f.file,'finance.requests.get',{requestId:p.requestId,expectedDatabaseEpoch:'E1'},async()=>{read=true;return lookup('E1',true);});assert.equal(read,true);assert.equal(r.result.found,true);
}finally{f.cleanup();}});
test('a lookup for a different epoch and a failed lookup cannot unlock an uncertain action',async()=>{const f=fixture();try{
 await assert.rejects(financeRequest(f.file,'finance.cashflow.create',p,unknown),{code:'outcome_unknown'});
 await financeRequest(f.file,'finance.requests.get',{requestId:p.requestId,expectedDatabaseEpoch:'E2'},async()=>lookup('E2',false));
 await assert.rejects(financeRequest(f.file,'finance.cashflow.create',p,unknown),{code:'reconciliation_required'});
 await assert.rejects(financeRequest(f.file,'finance.requests.get',{requestId:p.requestId,expectedDatabaseEpoch:'E1'},unknown),{code:'timeout'});
 await assert.rejects(financeRequest(f.file,'finance.cashflow.create',p,unknown),{code:'reconciliation_required'});
}finally{f.cleanup();}});

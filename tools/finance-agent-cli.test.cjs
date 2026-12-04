'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs'), os = require('node:os'), path = require('node:path'), net = require('node:net');
const { spawn } = require('node:child_process');
const cli = require('./cadence-agent.cjs');
const { financeRequest } = require('./finance-agent-recovery.cjs');
const base = ['finance.cashflow.create','--kind','expense','--accountId','account-default','--amount','9007199254740993','--date','2026-01-01','--expectedDatabaseEpoch','fixture-epoch','--ifRevision','0','--requestId','fixture-action'];
function child(args, endpoint, stdin='') { return new Promise((resolve,reject)=>{ const p=spawn(process.execPath,[path.join(__dirname,'cadence-agent.cjs'),...args],{env:{...process.env,CADENCE_AGENT_FILE:endpoint},windowsHide:true,stdio:['pipe','pipe','pipe']});let out='',err='';p.stdout.on('data',c=>out+=c);p.stderr.on('data',c=>err+=c);p.on('error',reject);p.on('close',code=>{try{resolve({code,body:JSON.parse(out),out,err});}catch(e){reject(e);}});p.stdin.end(stdin); }); }
test('CLI lost response survives process restart and requires epoch-scoped receipt lookup before identical retry', async()=>{
  const dir=fs.mkdtempSync(path.join(os.tmpdir(),'cadence-f9-cli-')),file=path.join(dir,'agent.json');let writes=0,lookups=0,drop=true,found=false;
  const server=net.createServer(s=>{let raw='';s.on('data',c=>{raw+=c;if(!raw.includes('\n'))return;const r=JSON.parse(raw);assert.equal(r.token,'fixture-secret');
    if(r.method==='finance.requests.get'){lookups++;s.end(JSON.stringify({ok:true,databaseEpoch:'fixture-epoch',financeRevision:0,marketRevision:0,result:{found}})+'\n');}
    else {writes++;assert.equal(r.params.amount,'9007199254740993');if(drop){s.end();return;}s.end(JSON.stringify({ok:true,databaseEpoch:'fixture-epoch',financeRevision:1,marketRevision:0,result:{id:'fixture-id'}})+'\n');}
  });});
  try{await new Promise(r=>server.listen(0,'127.0.0.1',r));fs.writeFileSync(file,JSON.stringify({protocol:1,port:server.address().port,token:'fixture-secret'}));
    let r=await child(base,file);assert.equal(r.body.error.code,'outcome_unknown');assert.equal(writes,1);assert.equal(r.body.error.requestId,'fixture-action');assert.ok(!r.out.includes('fixture-secret'));
    r=await child(base,file);assert.equal(r.body.error.code,'reconciliation_required');assert.equal(writes,1);
    const changed=[...base];changed[changed.indexOf('9007199254740993')]='1';r=await child(changed,file);assert.equal(r.body.error.code,'duplicate_request');assert.equal(writes,1);
    const reepoch=[...base];reepoch[reepoch.indexOf('fixture-epoch')]='new-epoch';r=await child(reepoch,file);assert.equal(r.body.error.code,'stale_database_epoch');assert.equal(writes,1);
    r=await child(['finance.requests.get','--requestId','fixture-action','--expectedDatabaseEpoch','fixture-epoch'],file);assert.equal(r.body.result.found,false);assert.equal(lookups,1);
    const rebased=[...base];rebased[rebased.indexOf('--ifRevision')+1]='1';r=await child(rebased,file);assert.equal(r.body.error.code,'duplicate_request');
    drop=false;r=await child(base,file);assert.equal(r.code,0);assert.equal(writes,2);
  }finally{await new Promise(r=>server.close(r));fs.rmSync(dir,{recursive:true,force:true});}
});
test('CLI BOM/multiline JSON and nested exact trade values cross TCP without coercion; extra fields fail before transport',async()=>{
 const dir=fs.mkdtempSync(path.join(os.tmpdir(),'cadence-f9-json-')),file=path.join(dir,'agent.json');let calls=[];
 const server=net.createServer(s=>{let raw='';s.on('data',c=>{raw+=c;if(!raw.includes('\n'))return;const r=JSON.parse(raw);calls.push(r);s.end(JSON.stringify({ok:true,databaseEpoch:'e',financeRevision:1,marketRevision:0,result:r.params})+'\n');});});
 try{await new Promise(r=>server.listen(0,'127.0.0.1',r));fs.writeFileSync(file,JSON.stringify({protocol:1,port:server.address().port,token:'secret'}));
 const p={assetId:'fixture-asset',kind:'opening',date:'2026-01-01',quantity:'0.00000001',price:'9007199254740993',fx:'25000.00000001',currency:'USD',note:'Ý tưởng\nDòng hai $() `x`',expectedDatabaseEpoch:'e',ifRevision:0,requestId:'multi'};
 let r=await child(['finance.trades.create','--input','-'],file,'\uFEFF'+JSON.stringify(p,null,2));assert.equal(r.code,0);assert.deepEqual(calls[0].params,p);
 r=await child(['finance.trades.create','--input','-'],file,JSON.stringify({...p,token:'never-print-me'}));assert.equal(r.body.error.code,'invalid_params');assert.equal(calls.length,1);assert.ok(!r.out.includes('never-print-me'));
 r=await child(['finance.cashflow.list','--fields','["token"]','--offset','10000'],file);assert.equal(r.body.error.code,'invalid_params');assert.equal(calls.length,1);
 }finally{await new Promise(r=>server.close(r));fs.rmSync(dir,{recursive:true,force:true});}
});
test('actual TCP timeout retains the stable action until bounded receipt lookup confirms it',async()=>{
 const dir=fs.mkdtempSync(path.join(os.tmpdir(),'cadence-f9-timeout-')),file=path.join(dir,'agent.json');let writes=0;
 const server=net.createServer(s=>{s.on('error',()=>{});let raw='';s.on('data',c=>{raw+=c;if(!raw.includes('\n'))return;const r=JSON.parse(raw);if(r.method==='finance.requests.get')s.end(JSON.stringify({ok:true,databaseEpoch:'E',financeRevision:1,marketRevision:0,result:{found:true,summary:true,response:{ok:true,databaseEpoch:'E',financeRevision:1,marketRevision:0,result:{id:'committed-qa'}}}})+'\n');else writes++;});});
 try{await new Promise(r=>server.listen(0,'127.0.0.1',r));const endpoint={port:server.address().port,token:'qa'},p={kind:'expense',accountId:'account-default',amount:'1',date:'2026-01-01',expectedDatabaseEpoch:'E',ifRevision:0,requestId:'timeout-qa'};
 await assert.rejects(financeRequest(file,'finance.cashflow.create',p,()=>cli.request(endpoint,'finance.cashflow.create',p,25)),{code:'outcome_unknown'});assert.equal(writes,1);
 await assert.rejects(financeRequest(file,'finance.cashflow.create',p,()=>cli.request(endpoint,'finance.cashflow.create',p,25)),{code:'reconciliation_required'});assert.equal(writes,1);
 const q={requestId:p.requestId,expectedDatabaseEpoch:'E',summary:true};const receipt=await financeRequest(file,'finance.requests.get',q,()=>cli.request(endpoint,'finance.requests.get',q,1000));assert.equal(receipt.result.response.result.id,'committed-qa');assert.equal(writes,1);
 }finally{await new Promise(r=>server.close(r));fs.rmSync(dir,{recursive:true,force:true});}
});

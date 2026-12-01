const { test } = require('node:test');
const assert = require('node:assert/strict');
const { createFinanceClient } = require('../src/finance-client.js');
test('credential configuration never enters financial request receipts or recovery exports', async () => {
  const calls=[]; const client=createFinanceClient({invoke:async(command,p)=>{calls.push([command,p]);return {ok:true,databaseEpoch:'qa',financeRevision:0,marketRevision:0,result:{enabled:true}};}});
  await client.query('finance.status'); await client.connect('configure',{endpoint:'https://relay.example',bootstrap:'qa-secret',deviceId:'qa'});
  assert.equal(calls[1][0],'finance_connect');assert.equal(calls[1][1].expectedDatabaseEpoch,'qa');assert.deepEqual(client.getRetiredRequests(),[]);
});
test('connection payload validates HTTPS origin and explicit crypto ID/unit mapping',()=>{
  const ui=require('../src/finance-connections.js');
  for(const value of ['http://relay.example','https://user:password@relay.example','https://relay.example?key=x','https://relay.example/path'])assert.throws(()=>ui.endpoint(value));
  assert.equal(ui.endpoint('https://relay.example/'),'https://relay.example');
  assert.deepEqual(ui.mapping('asset','bitcoin','coin'),{assetId:'asset',provider:'coingecko',instrumentId:'bitcoin',currency:'USD',unit:'coin',manualOverride:false});
  assert.throws(()=>ui.mapping('asset','BTC/USD','coin'));
});

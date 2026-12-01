const { test } = require('node:test');
const assert = require('node:assert/strict');
test('full Finance CSV archive import preserves content without bank mapping',()=>{const api=require('../src/finance-settings.js');assert.deepEqual(api.importPayload({format:'csvArchive',content:'nhip_finance_table,columns,row\n',duplicatePolicy:'reject'}),{format:'csvArchive',content:'nhip_finance_table,columns,row\n',duplicatePolicy:'reject'});});
let F = {};
try { F = require('../src/finance-settings.js'); } catch (e) { if (e.code !== 'MODULE_NOT_FOUND') throw e; }

test('CSV chunks preserve one BOM/header and exact quoted multiline values across all pages', async () => {
  assert.equal(typeof F.collectCsv, 'function');
  const rows = ['\uFEFFid,note,amount\r\n1,"coffee\nwith milk",9007199254740993\r\n', '2,"a,b",-2\r\n'];
  const seen = [];
  const content = await F.collectCsv(async p => {
    seen.push(p);
    return { content: rows[p.offset === 0 ? 0 : 1], header: ['id','note','amount'], total: 2, nextOffset: p.offset === 0 ? 1 : null, snapshotKey: { databaseEpoch:'e', financeRevision:2, marketRevision:0 } };
  }, 'events');
  assert.equal(content, rows.join(''));
  assert.deepEqual(seen.map(p=>p.offset), [0,1]);
  assert.equal(seen[1].snapshotKey.databaseEpoch, 'e');
  await assert.rejects(F.collectCsv(async p=>({content:'x',nextOffset:p.offset,snapshotKey:{}}),'events'), /advance/);
  await assert.rejects(F.collectCsv(async p=>({content:'x',nextOffset:p.offset===0?1:null,snapshotKey:{financeRevision:p.offset}}),'events'), /changed/);
});

test('backup byte/hex round trip is lossless and rejects malformed input', () => {
  assert.equal(typeof F.bytesToHex, 'function');
  const bytes = Uint8Array.from([0,1,15,16,127,128,255]);
  assert.equal(F.bytesToHex(bytes), '00010f107f80ff');
  assert.deepEqual(F.hexToBytes(F.bytesToHex(bytes)), bytes);
  assert.equal(F.bytesToHex(bytes.subarray(2,5)), '0f107f');
  assert.throws(()=>F.hexToBytes('0x01'), /hex/i);
  assert.throws(()=>F.hexToBytes('1'), /hex/i);
});

test('CSV mapping requires exact date and amount columns with explicit kind or default', () => {
  assert.equal(typeof F.importPayload, 'function');
  const v = {format:'csv',content:'Date,Amount\n2026-11-30,1',source:'my-bank',locale:'vi-VN',delimiter:';',mapping:{date:'Date',amount:'Amount',note:''},defaults:{kind:'expense',accountId:'account-default',categoryId:'category-unknown'},duplicatePolicy:'skip'};
  assert.deepEqual(F.importPayload(v).mapping,{date:'Date',amount:'Amount'});
  assert.equal(F.importPayload(v).content, v.content);
  assert.throws(()=>F.importPayload({...v,mapping:{date:'Date'}}),/amount/i);
  assert.throws(()=>F.importPayload({...v,defaults:{}}),/kind/i);
  assert.throws(()=>F.importPayload({...v,locale:'auto'}),/locale/i);
  assert.throws(()=>F.importPayload({...v,source:''}),/source/i);
  assert.throws(()=>F.importPayload({...v,mapping:{date:'Amount',amount:'Amount'}}),/same column/i);
  assert.equal(F.importPayload({format:'json',content:'{"money":"9007199254740993"}'}).content,'{"money":"9007199254740993"}');
});

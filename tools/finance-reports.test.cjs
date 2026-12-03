const {test}=require('node:test');const assert=require('node:assert/strict');
const R=require('../src/finance-analysis.js');
test('large report downloads yield and preserve complete CSV JSON HTML',async()=>{
 const report={sourceEvents:Array.from({length:5000},(_,i)=>({id:String(i),amount:'9007199254740993',note:'<script>quoted</script>'}))};
 for(const format of ['json','csv','html']){let yielded=0;const blob=await R.reportBlob(report,format,async()=>{yielded++;});const content=await blob.text();assert(yielded>1);assert(content.includes('4999'));if(format==='json')assert.deepEqual(JSON.parse(content),report);else{assert.equal((content.match(/9007199254740993/g)||[]).length,5000);if(format==='html')assert(!content.includes('<script>'));}}
});
test('report exports preserve every row and exact large money',()=>{
 const report={range:{from:'2000-01-01',to:'2024-12-31'},snapshotKey:{databaseEpoch:'epoch',marketRevision:9},history:Array.from({length:400},(_,i)=>({from:'2000-01-01',income:String(i),expense:'9007199254740993'})),sourceEvents:[{id:'=cmd',note:'Tiếng Việt, "quoted"\nline'}]};
 const csv=R.reportCsv(report);assert.equal((csv.match(/9007199254740993/g)||[]).length,400);assert.match(csv,/'=cmd/);assert.match(csv,/Tiếng Việt/);assert.match(csv,/""quoted""/);assert.deepEqual(JSON.parse(R.reportJson(report)),report);
});
test('print HTML escapes user content and contains complete history',()=>{
 const report={range:{from:'2024-01-01',to:'2024-02-29'},sourceEvents:[{note:'<script>alert(1)</script>'}],history:Array.from({length:250},(_,i)=>({from:String(i),income:'100'}))};
 const html=R.reportHtml(report);assert.ok(!html.includes('<script>'));assert.match(html,/&lt;script&gt;/);assert.match(html,/>249</);assert.match(html,/<!doctype html>/i);
});
test('report date ranges use calendar periods including leap dates',()=>{
 assert.deepEqual(R.periodRange('monthly','2024-02-29'),{from:'2024-02-01',to:'2024-02-29'});
 assert.deepEqual(R.periodRange('weekly','2024-01-01'),{from:'2024-01-01',to:'2024-01-01'});
 assert.deepEqual(R.periodRange('yearly','2024-02-29'),{from:'2024-01-01',to:'2024-02-29'});
 assert.throws(()=>R.periodRange('monthly','2024-02-30'));
});

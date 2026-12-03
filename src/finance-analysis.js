(function(root){
'use strict';
const escapeHtml=value=>String(value??'').replace(/[&<>"']/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
function rows(value,path='',output=[]){
 if(value!==null&&typeof value==='object'){
  const entries=Object.entries(value);if(!entries.length)output.push([path,Array.isArray(value)?'[]':'{}']);
  for(const[key,item]of entries)rows(item,path?path+'.'+key:key,output);
 }else output.push([path,value==null?'':String(value)]);
 return output;
}
function csvCell(value){const text=String(value??'');return '"'+(/^[\s]*[=+\-@\t\r]/.test(text)?"'":'')+text.replace(/"/g,'""')+'"';}
function reportCsv(report){return '\ufeff'+[['Field','Value'],...rows(report)].map(r=>r.map(csvCell).join(',')).join('\r\n');}
function reportJson(report){return JSON.stringify(report,null,2);}
function* reportFields(value,path=''){
 if(value!==null&&typeof value==='object'){
  if(!Object.keys(value).length)yield[path,Array.isArray(value)?'[]':'{}'];
  for(const key in value)if(Object.hasOwn(value,key))yield*reportFields(value[key],path?path+'.'+key:key);
 }else yield[path,value==null?'':String(value)];
}
function* jsonTokens(value){
 if(value===null||typeof value!=='object'){yield JSON.stringify(value);return;}
 const array=Array.isArray(value);yield array?'[':'{';let first=true;
 for(const key in value)if(Object.hasOwn(value,key)){if(!first)yield',';first=false;if(!array)yield JSON.stringify(key)+':';yield*jsonTokens(value[key]);}
 yield array?']':'}';
}
async function reportBlob(report,format,yieldTask=()=>new Promise(resolve=>setTimeout(resolve,0))){
 if(!['json','csv','html'].includes(format))throw Error('Choose JSON, CSV or HTML.');
 const parts=[],buffer=[];let count=0;
 const tokens=format==='json'?jsonTokens(report):(function*(){
  if(format==='csv')yield '\ufeff"Field","Value"\r\n';
  else yield reportHtml({range:report.range}).split('<tbody>')[0]+'<tbody>';
  for(const[field,value]of reportFields(report))yield format==='csv'?[field,value].map(csvCell).join(',')+'\r\n':'<tr><td>'+escapeHtml(field)+'</td><td>'+escapeHtml(value)+'</td></tr>';
  if(format==='html')yield '</tbody></table></body></html>';
 })();
 for(const token of tokens){buffer.push(token);if(++count%5000===0){parts.push(buffer.join(''));buffer.length=0;await yieldTask();}}
 if(buffer.length)parts.push(buffer.join(''));
 return new Blob(parts,{type:format==='json'?'application/json':format==='csv'?'text/csv;charset=utf-8':'text/html;charset=utf-8'});
}
function reportHtml(report){return '<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width"><title>Cadence finance report</title><style>body{font:14px system-ui,sans-serif;color:#172326;margin:32px}h1{font-size:25px}table{width:100%;border-collapse:collapse;table-layout:fixed}th,td{text-align:left;vertical-align:top;padding:7px;border-bottom:1px solid #ccd4d4;overflow-wrap:anywhere;white-space:pre-wrap}th:first-child,td:first-child{width:45%}thead{display:table-header-group}@media print{body{margin:0}tr{break-inside:avoid}}</style><body><h1>Cadence · Finance report</h1><p>Recorded data · '+escapeHtml(report.range?.from)+' – '+escapeHtml(report.range?.to)+'</p><p>All report fields, history and transaction references are included below. Use your browser’s Print / Save as PDF.</p><table><thead><tr><th>Field</th><th>Value</th></tr></thead><tbody>'+rows(report).map(([field,value])=>'<tr><td>'+escapeHtml(field)+'</td><td>'+escapeHtml(value)+'</td></tr>').join('')+'</tbody></table></body></html>';}
function periodRange(period,asOf){
 if(!/^\d{4}-\d{2}-\d{2}$/.test(asOf))throw Error('Choose a valid cutoff date.');
 const [year,month,day]=asOf.split('-').map(Number),d=new Date(0);d.setUTCFullYear(year,month-1,day);d.setUTCHours(0,0,0,0);
 if(year<1||year>9999||d.getUTCFullYear()!==year||d.getUTCMonth()!==month-1||d.getUTCDate()!==day)throw Error('Choose a valid cutoff date.');
 let from=asOf;if(period==='monthly')from=asOf.slice(0,7)+'-01';else if(period==='yearly')from=asOf.slice(0,4)+'-01-01';else if(period==='weekly'){d.setUTCDate(day-(d.getUTCDay()+6)%7);from=String(d.getUTCFullYear()).padStart(4,'0')+'-'+String(d.getUTCMonth()+1).padStart(2,'0')+'-'+String(d.getUTCDate()).padStart(2,'0');}else if(!['daily','custom'].includes(period))throw Error('Choose a report period.');
 return{from,to:asOf};
}
function mount({container,status,client,navigate}){
 const doc=container.ownerDocument,cash=root.FinanceCashflow,money=cash.formatMoney;
 container.classList.add('finance-reports');
 let state,disposed=false,generation=0,savedId=null,parentId=null,historyOffset=0,historyPage=null,historyVisible=false,busy=false,attempt=null,uncertain=false,receiptAbsent=false,epochMismatch=false;
 const today=cash.businessDate();let filter={period:'monthly',...periodRange('monthly',today),asOf:today};
 const el=(tag,text,cls)=>{const n=doc.createElement(tag);if(text!==undefined)n.textContent=text;if(cls)n.className=cls;return n;};
 const error=e=>{status.textContent=e.message||'The report could not be loaded.';};
 function button(label,action,primary=false,allowRecovery=false){const b=el('button',label,'finance-button'+(primary?' finance-primary':''));b.type='button';b.disabled=busy||(uncertain&&!allowRecovery);b.addEventListener('click',()=>{if(busy||(uncertain&&!allowRecovery))return;Promise.resolve().then(action).catch(error);});return b;}
 function field(parent,label,name,value,type){const l=el('label',undefined,'finance-field');l.append(el('span',label));const n=el('input');n.name=name;n.type=type;n.value=value;n.disabled=busy||uncertain;l.append(n);parent.append(l);return n;}
 function table(parent,headers,data){
  const scroll=el('div',undefined,'finance-table-scroll'),t=el('table',undefined,'finance-table'),h=el('thead'),tr=el('tr'),body=el('tbody'),pages=el('div',undefined,'finance-toolbar');let offset=0;
  for(const name of headers){const th=el('th',name);th.scope='col';tr.append(th);}h.append(tr);t.append(h,body);scroll.append(t);parent.append(scroll,pages);
  function show(){body.replaceChildren();pages.replaceChildren();let index=0,hasMore=false;
   for(const cells of typeof data==='function'?data():data){if(index++<offset)continue;if(body.children.length===100){hasMore=true;break;}const row=el('tr');for(const cell of cells){const td=el('td');if(cell?.nodeType)td.append(cell);else td.textContent=cell??'N/A';row.append(td);}body.append(row);}
   pages.append(el('span',body.children.length?`Rows ${offset+1}–${offset+body.children.length}`:'No rows','finance-caption'));if(offset)pages.append(button('Previous rows',()=>{offset=Math.max(0,offset-100);show();}));if(hasMore)pages.append(button('More rows',()=>{offset+=100;show();}));
  }show();
 }
 function download(content,name,type){const blob=content instanceof Blob?content:new Blob([content],{type}),url=URL.createObjectURL(blob),a=el('a');a.href=url;a.download=name;doc.body.append(a);a.click();a.remove();setTimeout(()=>URL.revokeObjectURL(url),1000);}
 async function exportReport(r,format){busy=true;render();status.textContent='Preparing complete report…';try{const blob=await reportBlob(r,format);if(!disposed){download(blob,'cadence-report.'+format);status.textContent='Complete report exported.';}}finally{busy=false;if(!disposed)render();}}
 const report=()=>state?.result?.report||state?.result;
 async function loadHistory(offset=historyOffset){const r=await client.query('finance.reports.list',{offset,limit:20});if(disposed)return;historyOffset=offset;historyPage=r.result;historyVisible=true;render();}
 async function open(id){savedId=id;parentId=null;await refresh();}
 async function newVersion(){const r=report();parentId=savedId;savedId=null;filter={period:r.range.period,from:r.range.from,to:r.range.to,asOf:r.range.asOf};await refresh();status.textContent='Review the refreshed report, then publish a new immutable version.';}
 async function completed(response){if(disposed)return;busy=false;uncertain=false;receiptAbsent=false;epochMismatch=false;attempt=null;savedId=response.result.id;parentId=null;state=response;if(historyVisible)await loadHistory();render();status.textContent='Report published. This version will remain unchanged.';}
 async function send(){busy=true;render();try{const response=await client.mutate(attempt.method,attempt.params,attempt.guards);await completed(response);}catch(e){busy=false;uncertain=e.code==='outcome_unknown';receiptAbsent=false;if(!uncertain)attempt=null;render();error(e);}}
 async function publish(){if(!state||savedId)return;attempt={method:'finance.reports.generate',params:{...filter,snapshotKey:report().snapshotKey,...(parentId?{parentId}:{})},guards:{expectedDatabaseEpoch:state.databaseEpoch,ifRevision:state.financeRevision,requestId:root.crypto?.randomUUID?.()||'report-'+Date.now()+'-'+Math.random().toString(16).slice(2)}};await send();}
 async function checkSave(){busy=true;render();try{const response=await client.query('finance.requests.get',{expectedDatabaseEpoch:attempt.guards.expectedDatabaseEpoch,requestId:attempt.guards.requestId});if(disposed)return;if(response.result.found){await completed(response.result.response);return;}receiptAbsent=true;status.textContent='No receipt was found. You may explicitly retry the original request with the same ID.';}catch(e){if(e.code==='stale_database_epoch'){epochMismatch=true;status.textContent='The database was replaced. Export and acknowledge this unresolved request; it cannot be replayed here.';}else error(e);}finally{busy=false;if(!disposed)render();}}
 function render(){if(disposed)return;const r=report();container.replaceChildren(el('p','PUBLISHED EVIDENCE AND LIVE ANALYSIS','finance-eyebrow'),el('h2','Reports'));
  const controls=el('div',undefined,'finance-toolbar'),label=el('label',undefined,'finance-field');label.append(el('span','Period'));const period=el('select');period.name='period';for(const p of ['daily','weekly','monthly','yearly','custom']){const option=el('option',p[0].toUpperCase()+p.slice(1));option.value=p;period.append(option);}period.value=filter.period;period.disabled=busy||uncertain;label.append(period);controls.append(label);
  const from=field(controls,'From','from',filter.from,'date'),to=field(controls,'Through','to',filter.to,'date'),at=field(controls,'Valuation cutoff','asOf',filter.asOf,'date');at.max=today;to.max=today;
  period.addEventListener('change',()=>{filter.period=period.value;if(period.value!=='custom'){Object.assign(filter,periodRange(period.value,at.value));from.value=filter.from;to.value=filter.to;}});
  at.addEventListener('change',()=>{filter.asOf=at.value;if(period.value!=='custom'){Object.assign(filter,periodRange(period.value,at.value));from.value=filter.from;to.value=filter.to;}});
  const keep=()=>{filter={period:period.value,from:from.value,to:to.value,asOf:at.value};};from.addEventListener('change',keep);to.addEventListener('change',keep);
  controls.append(button('Load live report',async()=>{keep();savedId=null;parentId=null;await refresh();}),button('Published history',()=>loadHistory(0)));container.append(controls);
  if(uncertain){const box=el('div',undefined,'finance-notice');box.append(el('p','Publication outcome is unknown. Request '+attempt.guards.requestId+'. Keep this request until its result is reconciled.'),button('Check publication',checkSave,false,true));if(receiptAbsent)box.append(button('Retry original request',send,false,true));if(epochMismatch){box.append(button('Download unresolved request',()=>download(reportJson(attempt),'cadence-unresolved-report.json','application/json'),false,true),button('Acknowledge unresolved publication',async()=>{attempt=null;uncertain=false;epochMismatch=false;receiptAbsent=false;savedId=null;await refresh();},false,true));}container.append(box);}
  if(r){const published=!!state.result.published&&!!state.result.report;container.append(el('p',published?`Published version ${state.result.version} · ${state.result.createdAt}`:parentId?'Live data · new version of a published report':'Live data · unpublished','finance-caption'));if(state.result.newerDataAvailable)container.append(el('p',state.result.correctionLabel,'finance-notice'));
   const actions=el('div',undefined,'finance-toolbar');actions.append(published?button('Create new version',newVersion,true):button('Publish this report',publish,true),button('Export CSV',()=>exportReport(r,'csv')),button('Export JSON',()=>exportReport(r,'json')),button('Print HTML / Save as PDF',()=>exportReport(r,'html')));container.append(actions);
   container.append(el('p',`${r.range?.from} – ${r.range?.to} · Valuation ${r.range?.asOf} · Epoch ${r.snapshotKey?.databaseEpoch} · Finance ${r.snapshotKey?.financeRevision} / Market ${r.snapshotKey?.marketRevision} · Formula ${r.snapshotKey?.formulaVersion}`,'finance-caption'));
   const summary=el('div',undefined,'finance-summary');for(const[label,n]of [['Earned income',r.summary?.income],['Consumption',r.summary?.expense],['Savings surplus',r.metrics?.savingsSurplus],['Recorded net worth',r.metrics?.recordedNetWorth]]){const box=el('div');box.append(el('span',label),el('strong',n==null?'N/A':money(n)));summary.append(box);}container.append(summary);
   container.append(el('p',r.coverage?.message||'Recorded data; unrecorded assets and liabilities are not independently verified.','finance-caption'));for(const alert of r.alerts||[])container.append(el('p',alert.message,'finance-notice'));
   const details=[['FI',r.fi],['Investment period results',r.investment?.period],['Allocation and holdings',r.portfolio?.positions],['Budget at cutoff',r.budget?.summary],['Debt obligations',r.debts],['Real wages and value reviews',r.realIncome]];for(const[label,value]of details){const section=el('details'),title=el('summary',label);section.append(title);table(section,['Metric','Value'],()=>reportFields(value||{}));container.append(section);}
   container.append(el('h3','Recorded history'));table(container,['From / through','Income','Consumption','Net worth','Valuation'],(r.history||[]).map(h=>[h.from+' / '+h.to,money(h.income),money(h.expense),money(h.recordedNetWorth),h.totalStatus+(h.carryForwardCount?' · Carry forward':'')]));if(!r.history?.length)container.append(el('p','No recorded activity or prices in this range.','finance-caption'));
   container.append(el('p',`${r.sourceEvents?.length||0} journal references. CSV, JSON and print HTML include every history row and source event. ${r.marketBrief?.message||''}`,'finance-caption'));
  }
  if(historyVisible&&historyPage){container.append(el('h3','Published history'));table(container,['Version','Range','Status','Open'],historyPage.items.map(item=>[String(item.version),item.range.from+' – '+item.range.to,item.newerDataAvailable?'Newer data / corrections available':'Published',button('Open version '+item.version,()=>open(item.id))]));const pages=el('div',undefined,'finance-toolbar');if(historyOffset>0)pages.append(button('Previous reports',()=>loadHistory(Math.max(0,historyOffset-20))));if(historyPage.nextOffset!==null)pages.append(button('More reports',()=>loadHistory(historyPage.nextOffset)));container.append(pages,el('p',historyPage.total+' published versions · full history available','finance-caption'));}
 }
 async function refresh(){if(disposed)return;if(busy||uncertain){status.textContent='Your publication request is kept. Reconcile it before refreshing.';return;}const token=++generation;container.setAttribute('aria-busy','true');try{const response=await client.query('finance.reports.get',savedId?{id:savedId}:filter);if(disposed||token!==generation)return;state=response;const actualRange=(response.result.report||response.result).range;if(actualRange)filter={period:actualRange.period,from:actualRange.from,to:actualRange.to,asOf:actualRange.asOf};render();status.textContent=savedId?'Published report loaded.':'Live report loaded from one finance snapshot.';}finally{if(!disposed&&token===generation)container.setAttribute('aria-busy','false');}}
 return{refresh,canLeave:()=>!busy&&!uncertain,dispose(){disposed=true;generation++;container.classList.remove('finance-reports');}};
}
const api={periodRange,reportCsv,reportJson,reportHtml,reportBlob,mount};if(typeof module!=='undefined'&&module.exports)module.exports=api;if(root)root.FinanceReports=api;
})(typeof window==='undefined'?null:window);

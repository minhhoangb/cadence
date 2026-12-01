(function (root) {
  'use strict';
  const columns = ['date', 'kind', 'amount', 'accountId', 'categoryId', 'externalId', 'note', 'source', 'incomeGroup', 'payee'];
  function bytesToHex(value) { return Array.from(new Uint8Array(value.buffer || value, value.byteOffset || 0, value.byteLength), n => n.toString(16).padStart(2, '0')).join(''); }
  function hexToBytes(value) {
    if (typeof value !== 'string' || !value.length || value.length % 2 || !/^[0-9a-f]+$/i.test(value)) throw Error('Invalid backup hex bytes.');
    return Uint8Array.from(value.match(/../g), n => parseInt(n, 16));
  }
  function importPayload(v) {
    if (!['csv', 'csvArchive', 'json'].includes(v.format)) throw Error('Choose Bank CSV, Finance CSV archive or JSON.');
    if (!v.content?.trim()) throw Error('Choose a file or paste its content.');
    if (v.format === 'json' || v.format === 'csvArchive') return { format: v.format, content: v.content, duplicatePolicy: v.duplicatePolicy || 'reject' };
    if (!['canonical', 'en-US', 'vi-VN'].includes(v.locale)) throw Error('Choose an explicit locale.');
    if (![',', ';', '\t'].includes(v.delimiter)) throw Error('Choose a comma, semicolon or tab delimiter.');
    if (!v.source?.trim()) throw Error('Enter a bank/source identity for duplicate detection.');
    if (!['reject', 'skip'].includes(v.duplicatePolicy)) throw Error('Choose a duplicate policy.');
    const mapping = Object.fromEntries(columns.filter(k => v.mapping?.[k]?.trim()).map(k => [k, v.mapping[k].trim()]));
    if (!mapping.date || !mapping.amount) throw Error('Map the date and amount columns.');
    if (!mapping.kind && !v.defaults?.kind) throw Error('Map a kind column or choose a default kind.');
    if (new Set(Object.values(mapping)).size !== Object.values(mapping).length) throw Error('Do not map the same column more than once.');
    const defaults = Object.fromEntries(['kind', 'accountId', 'categoryId'].filter(k => v.defaults?.[k]?.trim()).map(k => [k, v.defaults[k].trim()]));
    return { format: 'csv', content: v.content, source: v.source.trim(), locale: v.locale, delimiter: v.delimiter, mapping, defaults, duplicatePolicy: v.duplicatePolicy };
  }
  async function collectCsv(query, table) {
    const chunks = []; let offset = 0, snapshotKey;
    do {
      const result = await query({ format: 'csv', table, offset, limit: 1000, ...(snapshotKey ? { snapshotKey } : {}) });
      if (typeof result.content !== 'string') throw Error('Finance returned an invalid CSV chunk.');
      if (snapshotKey && JSON.stringify(result.snapshotKey) !== JSON.stringify(snapshotKey)) throw Error('Finance changed during export. Start a new export.');
      snapshotKey = result.snapshotKey;
      chunks.push(result.content);
      if (result.nextOffset == null) break;
      if (!Number.isSafeInteger(result.nextOffset) || result.nextOffset <= offset) throw Error('CSV export did not advance.');
      offset = result.nextOffset;
    } while (true);
    return chunks.join('');
  }
  function mount({ container, status, client, initialSnapshot }) {
    const doc = container.ownerDocument;
    let state = initialSnapshot || null, ctx = null, disposed = false, generation = 0;
    const el = (tag, text, cls) => { const n = doc.createElement(tag); if (text !== undefined) n.textContent = text; if (cls) n.className = cls; return n; };
    const section = el('section', undefined, 'finance-section'); section.dataset.financeDataTools = 'true';
    const dialog = el('dialog', undefined, 'finance-dialog'); dialog.setAttribute('aria-labelledby', 'finance-data-title'); doc.body.append(dialog);
    const message = el('p', '', 'finance-caption'); message.setAttribute('role', 'status');
    function button(text, action, primary = false) {
      const b = el('button', text, 'finance-button' + (primary ? ' finance-primary' : '')); b.type = 'button';
      b.addEventListener('click', () => { Promise.resolve().then(action).catch(e => { (ctx?.error || message).textContent = e.message; }); }); return b;
    }
    function field(parent, label, name, value = '', tag = 'input') {
      const l = el('label', undefined, 'finance-field'), n = el(tag); l.append(el('span', label), n); n.name = name; n.value = value; if (tag === 'input') n.type = 'text'; parent.append(l); return n;
    }
    function select(parent, label, name, options, value) {
      const n = field(parent, label, name, '', 'select'); for (const [key, title] of options) { const o = el('option', title); o.value = key; n.append(o); } n.value = value ?? options[0][0]; return n;
    }
    function download(value, name, type = 'application/json') {
      const blob = new Blob([value], { type }), url = URL.createObjectURL(blob), a = el('a'); a.href = url; a.download = name; doc.body.append(a); a.click(); a.remove(); setTimeout(() => URL.revokeObjectURL(url), 1000);
    }
    const alive = c => !disposed && ctx === c;
    const guards = r => ({ expectedDatabaseEpoch: r.databaseEpoch, ifRevision: r.financeRevision });
    const signature = r => JSON.stringify([r.databaseEpoch, r.financeRevision, r.marketRevision]);
    function locked(c) { return c.busy || c.uncertain || c.previewBusy; }
    function lock(c) {
      c.form.querySelectorAll('input,select,textarea,button').forEach(n => { n.disabled = n.dataset.recovery ? !!c.busy : !!locked(c); });
      c.save.disabled = !!locked(c) || (c.requiresPreview && !c.preview);
      if (c.check) c.check.disabled = !!c.busy;
      if (c.retry) c.retry.disabled = !!c.busy;
    }
    function invalidate(c, text) { c.preview = null; c.save.disabled = true; c.output.replaceChildren(); if (text) c.error.textContent = text; }
    function acknowledge(c, currentEpoch) {
      if (!alive(c)) return;
      invalidate(c, `The Finance database changed to ${currentEpoch}. This request remains unresolved in its original database. Download it before acknowledging. It will never be replayed into the new database.`);
      if (c.ack) return;
      c.retry && (c.retry.hidden = true);
      c.ack = button('Acknowledge unresolved request and close', () => { if (!alive(c)) return; c.uncertain = false; c.busy = false; close(c); });
      const exportRequest = button('Download original request', () => download(JSON.stringify(c.attempt, null, 2), 'cadence-unresolved-finance-request.json'));
      exportRequest.dataset.recovery = 'true'; c.ack.dataset.recovery = 'true';
      c.footer.append(exportRequest, c.ack);
    }
    function close(c) { if (!alive(c) || locked(c)) return; ctx = null; dialog.close(); c.focus?.isConnected && c.focus.focus(); }
    function open(title, saveText, requiresPreview = false) {
      if (ctx) return null;
      const form = el('form'), header = el('header'), h = el('h2', title); h.id = 'finance-data-title'; header.append(h);
      const body = el('div', undefined, 'finance-dialog-body'), output = el('div'), error = el('p', '', 'finance-form-error'), footer = el('footer'); error.setAttribute('role', 'alert'); output.setAttribute('aria-live', 'polite');
      const save = el('button', saveText, 'finance-button finance-primary'); save.type = 'submit';
      const c = { form, body, output, error, footer, save, requiresPreview, guards: state && guards(state), focus: doc.activeElement, preview: null, composing: false }; ctx = c;
      footer.append(button('Cancel', () => close(c)), save); form.append(header, body, error, footer); dialog.replaceChildren(form);
      form.addEventListener('compositionstart', () => { c.composing = true; }); form.addEventListener('compositionend', () => { c.composing = false; });
      form.addEventListener('keydown', e => { if (e.key === 'Enter' && (c.composing || e.isComposing || e.keyCode === 229)) e.preventDefault(); });
      form.addEventListener('submit', e => { e.preventDefault(); if (!locked(c) && !c.composing) Promise.resolve().then(() => c.submit?.()).catch(e => { c.error.textContent = e.message; }); });
      dialog.showModal(); lock(c); return c;
    }
    async function load() { return client.query('finance.status'); }
    async function current(c) {
      const r = await load(); if (!alive(c)) return null; state = r;
      if (c.attempt && r.databaseEpoch !== c.attempt.guards.expectedDatabaseEpoch) { acknowledge(c, r.databaseEpoch); return null; }
      c.guards = guards(r); return r;
    }
    function refreshControl(c) {
      if (c.reload) return;
      c.reload = button('Refresh data', async () => { if (locked(c)) return; const r = await current(c); if (!r) return; c.attempt = null; invalidate(c, 'Data refreshed. Your draft is kept. Preview it again.'); lock(c); }); c.footer.append(c.reload);
    }
    async function complete(c, response) {
      if (!alive(c)) return;
      c.busy = false; c.uncertain = false;
      if (c.attempt.method === 'finance.backup.create') {
        c.previewBusy = true; lock(c);
        try { const r = await client.query('finance.backup.read', { backupId: response.result.backupId }); if (!alive(c)) return; download(hexToBytes(r.result.dataHex), r.result.filename || 'cadence-finance.sqlite3', 'application/vnd.sqlite3'); }
        catch (e) { if (alive(c)) { c.previewBusy = false; c.error.textContent = e.message; c.save.textContent = 'Download created backup'; c.submit = () => complete(c, response); lock(c); } return; }
        c.previewBusy = false;
      }
      const restored = c.attempt.method === 'finance.backup.restore';
      close(c); message.textContent = restored ? 'Finance restored. A local safety backup of the previous Finance database was retained.' : c.attempt.method === 'finance.backup.create' ? 'Consistent SQLite backup downloaded.' : 'Import committed. All valid rows were saved together.';
      status.textContent = message.textContent;
      if (restored && response.result.safetyBackupId) section.append(button('Download pre-restore safety backup', async () => { const r = await client.query('finance.backup.read', { backupId: response.result.safetyBackupId, kind: 'safety' }); download(hexToBytes(r.result.dataHex), r.result.filename || 'cadence-finance-safety.sqlite3', 'application/vnd.sqlite3'); }));
      await refresh();
    }
    async function check(c) {
      if (!alive(c) || c.busy) return; c.busy = true; lock(c);
      try {
        const a = c.attempt, r = await client.query('finance.requests.get', { requestId: a.guards.requestId, expectedDatabaseEpoch: a.guards.expectedDatabaseEpoch }); if (!alive(c)) return;
        if (r.result.found) { await complete(c, r.result.response); return; }
        const latest = await load(); if (!alive(c)) return;
        if (latest.databaseEpoch !== a.guards.expectedDatabaseEpoch) { acknowledge(c, latest.databaseEpoch); return; }
        c.error.textContent = 'No receipt found. Current data has been read. Check again or explicitly retry the identical request.'; c.retry.hidden = false;
      } catch (e) { if (!alive(c)) return; c.error.textContent = e.message; if (e.code === 'stale_database_epoch') { try { const r = await load(); acknowledge(c, r.databaseEpoch); } catch (err) { c.error.textContent = err.message; } } }
      finally { if (alive(c)) { c.busy = false; lock(c); } }
    }
    async function write(c, method, params, retry = false) {
      if (!alive(c) || c.busy || c.previewBusy || (c.uncertain && !retry)) return;
      c.busy = true; c.error.textContent = ''; lock(c);
      if (!retry) c.attempt = { method, params, guards: { ...c.guards, requestId: crypto.randomUUID() } };
      try { const a = c.attempt, response = await client.mutate(a.method, a.params, a.guards); await complete(c, response); }
      catch (e) {
        if (!alive(c)) return; c.busy = false;
        if (['outcome_unknown', 'reconciliation_required'].includes(e.code)) {
          c.uncertain = true; c.error.textContent = 'The save result is unknown. Check its receipt before retrying. Your original request is kept.';
          if (!c.check) { c.check = button('Check save receipt', () => check(c)); c.retry = button('Retry identical request', () => { c.retry.hidden = true; return write(c, null, null, true); }); c.retry.hidden = true; c.footer.append(c.check, c.retry); }
        } else { c.uncertain = false; c.error.textContent = e.message; if (['stale_snapshot', 'stale_revision', 'stale_database_epoch'].includes(e.code)) { invalidate(c, e.message); refreshControl(c); } }
        lock(c);
      }
    }
    async function preview(c, method, payload) {
      if (!alive(c) || locked(c)) return; invalidate(c); c.previewBusy = true; c.error.textContent = ''; lock(c);
      try {
        const r = await client.query(method, payload); if (!alive(c)) return;
        if (r.databaseEpoch !== c.guards?.expectedDatabaseEpoch) { invalidate(c, 'Finance database changed. Refresh data and preview again.'); refreshControl(c); return; }
        if (!r.result.previewToken) throw Error('Finance did not return a preview token.');
        c.preview = { payload: JSON.stringify(payload), response: r }; c.guards = guards(r); state = r;
        const p = r.result;
        c.output.append(el('p', method === 'finance.backup.preview' ? `Valid SQLite backup · schema ${p.schemaVersion}. Source epoch: ${p.source?.databaseEpoch || 'unknown'}.` : `${p.validRows ?? 0} valid rows · ${p.duplicates ?? 0} duplicates.`, 'finance-notice'));
        if (p.summary || p.tables) { const pre = el('pre', JSON.stringify(p.summary || p.tables, null, 2), 'finance-caption'); pre.style.whiteSpace = 'pre-wrap'; c.output.append(pre); }
        if (p.errors?.length) { const list = el('ul'); for (const error of p.errors) list.append(el('li', `Row ${error.row}: ${error.message}`)); c.output.append(list); }
        if (p.canCommit === false || p.valid === false) c.preview = null;
      } catch (e) { if (alive(c)) c.error.textContent = e.message; }
      finally { if (alive(c)) { c.previewBusy = false; lock(c); } }
    }
    function approved(c, payload) {
      if (!c.preview || c.preview.payload !== JSON.stringify(payload)) throw Error('Preview the current file and options before saving.');
      if (signature(c.preview.response) !== signature(state)) { invalidate(c); throw Error('Finance changed. Preview again.'); }
      return { ...payload, previewToken: c.preview.response.result.previewToken };
    }
    function watch(c) { c.form.addEventListener('input', () => { if (!locked(c)) invalidate(c); }); c.form.addEventListener('change', () => { if (!locked(c)) invalidate(c); }); }
    function importDialog() {
      const c = open('Import Finance data', 'Commit import', true); if (!c) return;
      c.body.append(el('p', 'Preview checks every row before one atomic import. JSON merges exact IDs and surfaces conflicts; existing history is never overwritten.', 'finance-caption'));
      const format = select(c.body, 'File format', 'format', [['csv','Bank CSV'],['csvArchive','Full Finance CSV archive'],['json','Full Finance JSON archive']], 'csv');
      const file = field(c.body, 'Choose CSV or JSON file', 'importFile', '', 'input'); file.type = 'file'; file.accept = '.csv,.json,text/csv,application/json';
      const content = field(c.body, 'File content · review or paste', 'content', '', 'textarea'); content.rows = 6; content.spellcheck = false;
      const csv = el('fieldset'); csv.append(el('legend', 'CSV interpretation · explicit locale and column names')); c.body.append(csv);
      const source = field(csv, 'Bank / source identity', 'bankSource', ''), locale = select(csv, 'Date and amount locale', 'locale', [['canonical','Canonical · YYYY-MM-DD / integer VND'],['en-US','en-US · MM/DD/YYYY / 1,000.00'],['vi-VN','vi-VN · DD/MM/YYYY / 1.000,00']], 'canonical');
      const delimiter = select(csv, 'Delimiter', 'delimiter', [[',','Comma'],[';','Semicolon'],['\t','Tab']], ',');
      const grid = el('div', undefined, 'finance-form-grid'); csv.append(grid); const mapping = {};
      for (const key of columns) mapping[key] = field(grid, key + ' column' + (['date','amount'].includes(key) ? ' (required)' : ' (optional)'), 'mapping-' + key, ['date','amount','kind'].includes(key) ? key : '');
      const defaults = el('fieldset'); defaults.append(el('legend', 'Defaults when a mapped column is empty or omitted')); csv.append(defaults);
      const kind = select(defaults, 'Default transaction kind', 'defaultKind', [['','Require mapped kind'],['expense','Expense'],['income','Income']], '');
      const account = field(defaults, 'Default account ID', 'defaultAccount', 'account-default'), category = field(defaults, 'Default category ID', 'defaultCategory', 'category-unknown');
      const policy = select(c.body, 'Duplicate external IDs', 'duplicatePolicy', [['reject','Reject duplicate batch'],['skip','Skip known duplicates']], 'reject');
      c.body.append(el('p', 'Column names must match the header exactly. Dates and amounts use the selected locale. No ambiguous locale guessing. Account and category values are stable IDs.', 'finance-caption'), c.output);
      const read = () => importPayload({ format: format.value, content: content.value, source: source.value, locale: locale.value, delimiter: delimiter.value, mapping: Object.fromEntries(columns.map(k => [k, mapping[k].value])), defaults: {kind:kind.value,accountId:account.value,categoryId:category.value}, duplicatePolicy:policy.value });
      c.footer.prepend(button('Preview import', () => preview(c, 'finance.import.preview', read()))); c.submit = () => write(c, 'finance.import.commit', approved(c, read()));
      format.addEventListener('change', () => { csv.hidden = format.value !== 'csv'; });
      let fileVersion = 0;
      file.addEventListener('change', async () => { const v = ++fileVersion, f = file.files?.[0]; if (!f) return; c.previewBusy = true; lock(c); try { const text = await f.text(); if (!alive(c) || v !== fileVersion) return; content.value = text; if (/\.json$/i.test(f.name)) format.value = 'json'; else format.value = text.trimStart().startsWith('nhip_finance_table,columns,row') ? 'csvArchive' : 'csv'; csv.hidden = format.value !== 'csv'; invalidate(c); } catch (e) { if (alive(c)) c.error.textContent = e.message; } finally { if (alive(c)) { c.previewBusy = false; lock(c); } } });
      watch(c); content.focus();
    }
    function restoreDialog() {
      const c = open('Restore Finance database', 'Restore Finance', true); if (!c) return;
      c.body.append(el('p', 'Restore replaces Finance only. Tasks, projects and notes are unaffected. The current Finance database is saved as a local safety backup before replacement. A successful restore creates a new database epoch and invalidates open previews.', 'finance-notice'));
      const file = field(c.body, 'Choose a Finance SQLite backup', 'restoreFile'); file.type = 'file'; file.accept = '.sqlite3,.sqlite,application/vnd.sqlite3';
      const info = el('p', 'Choose a backup, validate it, then explicitly select Restore Finance.', 'finance-caption'); c.body.append(info, c.output); let dataHex = '', fileVersion = 0;
      file.addEventListener('change', async () => { const v = ++fileVersion, f = file.files?.[0]; if (!f) return; dataHex = ''; invalidate(c); c.previewBusy = true; lock(c); try { const bytes = await f.arrayBuffer(); if (!alive(c) || v !== fileVersion) return; dataHex = bytesToHex(bytes); info.textContent = f.name + ' · ' + bytes.byteLength + ' bytes. Validate before restoring.'; } catch (e) { if (alive(c)) c.error.textContent = e.message; } finally { if (alive(c)) { c.previewBusy = false; lock(c); } } });
      const read = () => { if (!dataHex) throw Error('Choose a nonempty SQLite backup first.'); return { dataHex }; };
      c.footer.prepend(button('Validate backup', () => preview(c, 'finance.backup.preview', read()))); c.submit = () => write(c, 'finance.backup.restore', approved(c, read())); watch(c); file.focus();
    }
    function backupDialog() { const c = open('Create Finance backup', 'Download SQLite backup'); if (!c) return; c.body.append(el('p', 'Create a consistent SQLite backup including all recorded Finance history. The download contains private financial data. Device secrets are not included.', 'finance-caption')); c.submit = () => write(c, 'finance.backup.create', {}); }
    async function exportData(format, table) {
      if (ctx) return; const c = open('Export Finance data', 'Export'); if (!c) return; c.save.hidden = true; c.previewBusy = true; lock(c);
      c.body.append(el('p', 'Exporting all history from one snapshot…', 'finance-caption'));
      try { let content; if (format === 'json') { const r = await client.query('finance.export', {format:'json'}); content = r.result.content; } else content = await collectCsv(async p => { const r = await client.query('finance.export', p); return r.result; }, table);
        if (!alive(c)) return; download(content, 'cadence-finance' + (table ? '-' + table : '') + '.' + format, format === 'csv' ? 'text/csv;charset=utf-8' : 'application/json'); c.previewBusy = false; close(c); message.textContent = 'All Finance history exported from one snapshot.';
      } catch (e) { if (alive(c)) { c.previewBusy = false; c.error.textContent = e.message; lock(c); } }
    }
    section.append(el('h3', 'Finance data'), el('p', 'Export the full archive, import bank transactions, or keep a consistent SQLite backup.', 'finance-caption'));
    const actions = el('div', undefined, 'finance-toolbar'); actions.append(button('Export full JSON archive', () => exportData('json')), button('Import CSV / JSON', importDialog), button('Download SQLite backup', backupDialog), button('Restore Finance…', restoreDialog)); section.append(actions);
    const csvActions = el('div', undefined, 'finance-toolbar');
    const table = select(csvActions, 'CSV content · all history', 'exportTable', [['archive','All Finance tables · round-trip archive'],...['events','postings','expense_lines','accounts','categories','assets','asset_events','asset_values','debts','debt_terms','debt_payments','goal_versions','budget_groups','budget_category_settings','budget_assignments','budget_targets','budget_rollovers','budget_scope_events','recurring_rules','recurring_occurrences','real_income_profiles','real_income_costs','real_income_reviews','real_income_line_successors','report_snapshots','valuation_snapshots','finance_settings','finance_onboarding','import_external_ids'].map(x=>[x,x.replaceAll('_',' ')])]); csvActions.append(button('Export table CSV', () => exportData('csv', table.value))); section.append(csvActions, message); container.append(section);
    const connections = root?.FinanceConnections?.mount({ container, client });
    dialog.addEventListener('cancel', e => { if (ctx && locked(ctx)) e.preventDefault(); });
    dialog.addEventListener('close', () => { if (!dialog.open && ctx && !locked(ctx)) { const c = ctx; ctx = null; c.focus?.isConnected && c.focus.focus(); } });
    async function refresh() {
      await connections?.refresh();
      if (disposed) return; const token = ++generation, r = await load(); if (disposed || token !== generation) return;
      const changed = state && signature(state) !== signature(r); state = r;
      if (ctx && changed && !ctx.busy && !ctx.uncertain) { invalidate(ctx, 'Finance changed. Your draft is kept; preview it again.'); ctx.guards = guards(r); lock(ctx); }
    }
    return { refresh, hasDraft: () => !!ctx || connections?.hasDraft(), canLeave: () => (!ctx || !locked(ctx)) && connections?.canLeave() !== false, dispose() { disposed = true; generation++; ctx = null; connections?.dispose(); dialog.close(); dialog.remove(); section.remove(); } };
  }
  const api = { mount, collectCsv, bytesToHex, hexToBytes, importPayload };
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
  if (root) root.FinanceDataTools = api;
})(typeof window === 'undefined' ? null : window);

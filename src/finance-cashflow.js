(function (root) {
  'use strict';
  function parseAmount(value) {
    const raw = String(value).trim();
    if (!/^-?\d+$/.test(raw)) throw Error('Enter whole VND without separators or decimals.');
    const n = BigInt(raw);
    if (n < -9223372036854775808n || n > 9223372036854775807n) throw Error('Amount exceeds the supported VND range.');
    return n.toString();
  }
  const formatMoney = value => new Intl.NumberFormat('en-US', { maximumFractionDigits: 0 }).format(BigInt(value)) + ' ₫';
  function validateSplits(amount, lines) {
    let sum = 0n;
    const result = lines.map(line => {
      const n = parseAmount(line.amount);
      if (!line.categoryId || BigInt(n) <= 0n) throw Error('Each split needs a category and a positive amount.');
      sum += BigInt(n);
      return { ...(line.id ? { id: line.id } : {}), categoryId: line.categoryId, amount: n };
    });
    if (!result.length || sum !== BigInt(parseAmount(amount))) throw Error('Split amounts must add up to the transaction amount.');
    return result;
  }
  function monthRange(month) {
    if (!/^\d{4}-\d{2}$/.test(month)) throw Error('Choose a valid month.');
    const [year, m] = month.split('-').map(Number);
    if (year < 1 || m < 1 || m > 12) throw Error('Choose a valid month.');
    const days = m === 2 ? (year % 4 === 0 && (year % 100 !== 0 || year % 400 === 0) ? 29 : 28) : [4, 6, 9, 11].includes(m) ? 30 : 31;
    return { from: month + '-01', to: month + '-' + days };
  }
  const businessDate = (now = new Date()) => new Intl.DateTimeFormat('en-CA', { timeZone: 'Asia/Ho_Chi_Minh', year: 'numeric', month: '2-digit', day: '2-digit' }).format(now);
  const entryKeys = ['kind', 'accountId', 'amount', 'date', 'toAccountId', 'fee', 'categoryId', 'splits', 'incomeGroup', 'source', 'payee', 'note', 'refundLineId'];
  const entryPayload = entry => Object.fromEntries(entryKeys.filter(key => entry[key] !== undefined).map(key => [key, entry[key]]));

  function mount({ container, status, client, navigate }) {
    const doc = container.ownerDocument;
    const filters = { ...monthRange(businessDate().slice(0, 7)), limit: 20, offset: 0, keyword: '', history: false };
    let state, disposed = false, generation = 0, context = null, previousFocus, lastUndo = null, openingSnapshot = null;
    let accounts = [], categories = [];
    const dialog = doc.createElement('dialog');
    dialog.className = 'finance-dialog'; dialog.setAttribute('aria-labelledby', 'finance-dialog-title');
    doc.body.append(dialog);
    function el(tag, text, className) { const n = doc.createElement(tag); if (text !== undefined) n.textContent = text; if (className) n.className = className; return n; }
    function button(label, action, className = 'finance-button') { const b = el('button', label, className); b.type = 'button'; b.addEventListener('click', action); return b; }
    const report = error => { status.textContent = error.message || 'Finance could not complete this action.'; };
    function run(action) { return () => { Promise.resolve().then(action).catch(report); }; }
    function guarded(fn) { return run(async () => { const snapshot = state; await choices(); if (disposed) return; openingSnapshot = snapshot; try { fn(); } finally { openingSnapshot = null; } }); }
    function money(value) { return formatMoney(value ?? '0'); }
    function accountName(id) { return accounts.find(a => a.id === id)?.name || id; }
    function categoryName(id) { return categories.find(c => c.id === id)?.name || id; }
    function mergeChoices(target, incoming) { const map = new Map(target.map(v => [v.id, v])); for (const v of incoming) map.set(v.id, v); return [...map.values()]; }
    async function choices() {
      let snapshot = null; const loaded = {};
      for (const method of ['accounts', 'categories']) {
        let list = [];
        for (let offset = 0; offset !== null;) {
          const response = await client.query(`finance.${method}.list`, { includeArchived: true, offset, limit: 100 });
          if (snapshot && (snapshot.databaseEpoch !== response.databaseEpoch || snapshot.financeRevision !== response.financeRevision)) throw Error('Finance changed while loading choices. Open this action again.');
          snapshot = response;
          list = mergeChoices(list, response.result.items); offset = response.result.nextOffset;
        }
        loaded[method] = list;
      }
      accounts = loaded.accounts; categories = loaded.categories;
    }
    function field(body, label, name, value = '', type = 'text') {
      const wrapper = el('label', undefined, 'finance-field'); wrapper.append(el('span', label));
      const input = el(type === 'textarea' ? 'textarea' : 'input');
      if (type !== 'textarea') input.type = type;
      input.name = name; input.value = value ?? ''; if (type === 'text') input.maxLength = 200;
      if (type === 'textarea') { input.maxLength = 4000; input.rows = 3; }
      wrapper.append(input); body.append(wrapper); return input;
    }
    function select(body, label, name, values, value) {
      const wrapper = el('label', undefined, 'finance-field'); wrapper.append(el('span', label));
      const input = el('select'); input.name = name;
      for (const [id, title] of values) { const option = el('option', title); option.value = id; input.append(option); }
      input.value = value ?? values[0]?.[0] ?? ''; wrapper.append(input); body.append(wrapper); return input;
    }
    function accountSelect(body, name = 'accountId', selected = 'account-default') { return select(body, name === 'toAccountId' ? 'To account' : 'Account', name, accounts.filter(a => !a.archived || a.id === selected).map(a => [a.id, a.name + (a.archived ? ' (archived)' : '')]), selected); }
    function categorySelect(body, name = 'categoryId', selected = 'category-unknown') { return select(body, 'Category', name, categories.filter(a => !a.archived || a.id === selected).map(a => [a.id, a.name + (a.archived ? ' (archived)' : '')]), selected); }
    function amountField(body, label, name, value = '') { const input = field(body, label, name, value); input.inputMode = 'numeric'; input.placeholder = 'Whole VND, e.g. 100000'; return input; }
    function open(title, submitLabel = 'Save') {
      const inherited = dialog.open && context ? { guards: { ...context.guards }, snapshot: context.originSnapshot } : null;
      const sourceSnapshot = openingSnapshot || state;
      if (!dialog.open) previousFocus = doc.activeElement;
      const form = el('form'); const header = el('header'); const heading = el('h2', title); heading.id = 'finance-dialog-title'; header.append(heading);
      const body = el('div', undefined, 'finance-dialog-body'); const error = el('p', '', 'finance-form-error'); error.setAttribute('role', 'alert');
      const footer = el('footer'); const cancel = button('Cancel', () => { if (!context?.busy && !context?.uncertain) dialog.close(); });
      const save = el('button', submitLabel, 'finance-button finance-primary'); save.type = 'submit';
      footer.append(cancel, save); form.append(header, body, error, footer); dialog.replaceChildren(form);
      const ctx = { form, body, error, footer, save, cancel, guards: inherited?.guards || { expectedDatabaseEpoch: sourceSnapshot.databaseEpoch, ifRevision: sourceSnapshot.financeRevision }, originSnapshot: inherited?.snapshot || sourceSnapshot, composing: false, busy: false, uncertain: false, attempt: null };
      context = ctx;
      form.addEventListener('compositionstart', () => { ctx.composing = true; });
      form.addEventListener('compositionend', () => { ctx.composing = false; });
      form.addEventListener('keydown', event => { if (event.key === 'Enter' && (event.isComposing || event.keyCode === 229 || ctx.composing)) event.preventDefault(); });
      form.addEventListener('submit', event => { event.preventDefault(); if (!ctx.composing) void submit(ctx); });
      if (!dialog.open) dialog.showModal();
      queueMicrotask(() => { if (context === ctx) { body.querySelector('input,select,textarea')?.focus(); if (ctx.build && ctx.guards.ifRevision !== state.financeRevision) staleDraft(ctx, ctx.originSnapshot); } });
      return ctx;
    }
    dialog.addEventListener('cancel', event => { if (context?.busy || context?.uncertain) event.preventDefault(); });
    dialog.addEventListener('close', () => { if (dialog.open) return; context = null; previousFocus?.isConnected && previousFocus.focus(); });
    function lock(ctx, locked) { for (const input of ctx.form.querySelectorAll('input,select,textarea,button')) input.disabled = locked; }
    async function saved(ctx, response) {
      if (disposed || context !== ctx) return;
      lastUndo = ctx.undo?.(response.result) || null;
      ctx.busy = false; ctx.uncertain = false; dialog.close();
      try { await refresh(); status.textContent = 'Saved.'; } catch (error) { status.textContent = 'Saved. ' + error.message; }
    }
    async function submit(ctx, retryAttempt = false) {
      if (ctx !== context || ctx.busy || ctx.previewBusy || (ctx.uncertain && !retryAttempt) || !ctx.build) return;
      if (ctx.stale && !retryAttempt) { ctx.error.textContent = 'Compare the latest data before saving this stale draft.'; return; }
      ctx.error.textContent = '';
      try {
        if (!retryAttempt) {
          const { method, params } = ctx.build();
          const signature = JSON.stringify({ method, params });
          if (!ctx.attempt || ctx.attempt.signature !== signature) ctx.attempt = { method, params, signature, guards: { ...ctx.guards, requestId: crypto.randomUUID() } };
        }
        const a = ctx.attempt;
        ctx.busy = true; lock(ctx, true);
        const response = await client.mutate(a.method, a.params, a.guards);
        await saved(ctx, response);
      } catch (error) {
        if (disposed || context !== ctx) return;
        ctx.busy = false;
        if (error.code === 'outcome_unknown' || error.code === 'reconciliation_required') {
          ctx.uncertain = true;
          ctx.error.textContent = 'The save result is unknown. Check this request before retrying.';
          let check = ctx.footer.querySelector('[data-check-save]');
          if (!check) { check = button('Check save', run(async () => {
            check.disabled = true;
            try {
              const a = ctx.attempt;
              const receipt = await client.query('finance.requests.get', { requestId: a.guards.requestId, expectedDatabaseEpoch: a.guards.expectedDatabaseEpoch });
              if (context !== ctx || disposed) return;
              if (receipt.result.found) await saved(ctx, receipt.result.response);
              else { ctx.error.textContent = 'No committed receipt yet. You can check again or retry the same save.'; retry.hidden = false; }
            } finally { check.disabled = false; }
          })); check.dataset.checkSave = ''; ctx.footer.append(check); }
          check.disabled = false;
          const retry = ctx.footer.querySelector('[data-retry-save]') || button('Retry same save', () => { retry.hidden = true; void submit(ctx, true); });
          retry.dataset.retrySave = ''; retry.hidden = true; ctx.footer.append(retry);
        } else {
          ctx.uncertain = false; lock(ctx, false); ctx.error.textContent = error.message;
          if (error.code === 'stale_revision') { staleDraft(ctx, ctx.originSnapshot); await refresh({}); }
          if (error.code === 'stale_database_epoch') { ctx.error.textContent = 'Finance was restored. This draft cannot be replayed in the new database.'; await client.query('finance.status').catch(report); }
        }
      }
    }
    function entryEditor(kind, original = null, rule = null) {
      const e = original || { kind, accountId: 'account-default', amount: '', date: businessDate(), incomeGroup: 'active', fee: '0', note: '' };
      const title = rule ? (rule.id ? 'Edit recurring rule' : 'New recurring rule') : original ? 'Edit transaction' : kind === 'transfer' ? 'Transfer money' : kind === 'income' ? 'Add income' : 'Add expense';
      const ctx = open(title); const b = ctx.body; ctx.sourceId = rule?.id || original?.id; ctx.sourceCatalog = rule?.id ? 'recurring' : null;
      let name, frequency, interval, active;
      if (rule) { name = field(b, 'Rule name', 'ruleName', rule.name); frequency = select(b, 'Repeat', 'frequency', [['monthly', 'Monthly'], ['weekly', 'Weekly'], ['daily', 'Daily']], rule.frequency || 'monthly'); interval = field(b, 'Every (periods)', 'interval', rule.interval || '1', 'number'); interval.min = '1'; active = field(b, 'Rule active', 'active', '', 'checkbox'); active.checked = rule.active !== false; }
      const account = accountSelect(b, 'accountId', e.accountId);
      const date = field(b, rule ? 'First due date' : 'Date', 'date', rule?.startDate || e.date, 'date'); date.required = true;
      if (!rule) date.max = businessDate();
      const amount = amountField(b, 'Amount (VND)', 'amount', e.amount); amount.required = true;
      let to, fee, group, source, payee, cat, splitToggle; const splitRows = [];
      if (kind === 'income') { group = select(b, 'Income group', 'incomeGroup', [['active', 'Active'], ['scalable', 'Scalable'], ['passive', 'Passive']], e.incomeGroup); source = field(b, 'Source', 'source', e.source); }
      if (kind === 'transfer') { to = accountSelect(b, 'toAccountId', e.toAccountId || accounts.find(a => !a.archived && a.id !== e.accountId)?.id); fee = amountField(b, 'Fee (VND)', 'fee', e.fee || '0'); cat = categorySelect(b, 'categoryId', e.categoryId || 'category-unknown'); b.append(el('p','A budget category funds the principal when money leaves an on-budget account for an off-budget account. Only the fee is an expense.','finance-caption')); }
      if (kind === 'expense') {
        payee = field(b, 'Payee (optional)', 'payee', e.payee); cat = categorySelect(b, 'categoryId', e.splits?.[0]?.categoryId || e.categoryId);
        splitToggle = field(b, 'Split between categories', 'useSplits', '', 'checkbox'); splitToggle.checked = (e.splits?.length || 0) > 1;
        const splitBox = el('div', undefined, 'finance-splits');
        function addSplit(line = {}) {
          const row = el('div', undefined, 'finance-split-row'); const c = categorySelect(row, 'splitCategory', line.categoryId); const a = amountField(row, 'Split amount (VND)', 'splitAmount', line.amount || '');
          const item = { row, c, a, id: line.id }; const remove = button('Remove split', () => { row.remove(); splitRows.splice(splitRows.indexOf(item), 1); }); row.append(remove); splitRows.push(item); splitBox.append(row);
        }
        for (const line of e.splits?.length ? e.splits : [{ categoryId: 'category-unknown', amount: e.amount }]) addSplit(line);
        const add = button('+ Add split', () => addSplit()); splitBox.append(add); b.append(splitBox);
        const showSplits = () => { splitBox.hidden = !splitToggle.checked; cat.disabled = splitToggle.checked; };
        splitToggle.addEventListener('change', showSplits); showSplits();
      }
      const note = field(b, 'Note', 'note', e.note, 'textarea');
      const reason = original && !rule ? field(b, 'Reason for correction', 'reason', '') : null;
      ctx.build = () => {
        const value = { kind, accountId: account.value, amount: parseAmount(amount.value), date: date.value, note: note.value };
        if (kind === 'income') { value.incomeGroup = group.value; value.source = source.value; }
        if (kind === 'expense') { value.payee = payee.value; if (splitToggle.checked) value.splits = validateSplits(value.amount, splitRows.map(r => ({ id: r.id, categoryId: r.c.value, amount: r.a.value }))); else if(e.splits?.length===1)value.splits=validateSplits(value.amount,[{id:e.splits[0].id,categoryId:cat.value,amount:value.amount}]);else value.categoryId = cat.value; }
        if (kind === 'transfer') { value.toAccountId = to.value; value.fee = parseAmount(fee.value); value.categoryId = cat.value; }
        if (kind === 'refund') value.refundLineId = e.refundLineId;
        if (rule) { const n = Number(interval.value); if (!Number.isInteger(n) || n < 1) throw Error('Choose a positive recurrence interval.'); return { method: rule.id ? 'finance.recurring.update' : 'finance.recurring.create', params: { ...(rule.id ? { id: rule.id } : {}), name: name.value, startDate: date.value, frequency: frequency.value, interval: n, active: active.checked, entry: value } }; }
        if (original) return { method: 'finance.cashflow.update', params: { id: e.id, entry: { ...entryPayload(e), ...value, splits: value.splits || (kind === 'expense' ? [] : e.splits || []) }, reason: reason.value } };
        const { kind: ignored, ...transfer } = value;
        return { method: kind === 'transfer' ? 'finance.transfers.create' : 'finance.cashflow.create', params: kind === 'transfer' ? transfer : value };
      };
      if (!rule) ctx.undo = saved => original
        ? { method: 'finance.cashflow.update', params: { id: saved.id, entry: entryPayload(e), reason: 'Undo correction' } }
        : { method: 'finance.cashflow.void', params: { id: saved.id, reason: 'Undo entry' } };
    }
    function actionDialog(title, method, params, undo) {
      const ctx = open(title, method === 'finance.recurring.confirm' ? 'Record occurrence' : 'Save change');
      ctx.sourceId = params.id;
      ctx.body.append(el('p', 'This change is recorded in the journal. Existing history is retained.', 'muted'));
      const reason = method === 'finance.recurring.confirm' ? null : field(ctx.body, 'Reason', 'reason', params.reason || '');
      ctx.build = () => ({ method, params: { ...params, ...(reason ? { reason: reason.value } : {}) } }); ctx.undo = undo;
    }
    function refundEditor(e) {
      const ctx = open('Record refund'); const lines = e.splits || [];
      const line = select(ctx.body, 'Original expense line', 'lineId', lines.map(l => [l.id, `${categoryName(l.categoryId)} · ${money(l.amount)}`]), lines[0]?.id);
      const account = accountSelect(ctx.body); const date = field(ctx.body, 'Date received', 'date', businessDate(), 'date'); date.max = businessDate();
      const amount = amountField(ctx.body, 'Refund amount (VND)', 'amount'); const note = field(ctx.body, 'Note', 'note', '', 'textarea');
      ctx.build = () => ({ method: 'finance.cashflow.refund', params: { lineId: line.value, accountId: account.value, date: date.value, amount: parseAmount(amount.value), note: note.value } });
      ctx.undo = saved => ({ method: 'finance.cashflow.void', params: { id: saved.id, reason: 'Undo refund' } });
    }
    function balanceEditor(a, opening) {
      const ctx = open(opening ? 'Opening balance' : 'Reconcile balance');
      ctx.body.append(el('p', `${a.name} · ${money(a.balance)} ${a.balanceStatus === 'tracked' ? '(tracked)' : '(recorded)'}`, 'muted'));
      const date = field(ctx.body, 'Date', 'date', opening ? filters.from : businessDate(), 'date'); date.max = businessDate();
      const amount = amountField(ctx.body, opening ? 'Opening amount (VND)' : 'Observed balance (VND)', 'amount', opening ? '' : a.balance);
      const reason = field(ctx.body, 'Reason', 'reason', opening ? 'Opening balance' : '');
      const preview = el('p', '', 'muted'); ctx.body.append(preview);
      let comparison = null;
      const signature = () => JSON.stringify([a.id, date.value, parseAmount(amount.value)]);
      if (opening) preview.textContent = 'Opening balance is equity, not income.';
      else {
        let serial = 0;
        const compare = button('Compare balance', async () => {
        const request = ++serial;
        ctx.previewBusy = true; ctx.save.disabled = true; compare.disabled = true;
        try {
          const before = signature(); const response = await client.query('finance.accounts.previewReconcile', { accountId: a.id, date: date.value, amount: parseAmount(amount.value) });
          if (context !== ctx || ctx.busy || ctx.uncertain || request !== serial || before !== signature()) return;
          comparison = { signature: before, token: response.result.previewToken };
          ctx.guards = { expectedDatabaseEpoch: response.databaseEpoch, ifRevision: response.financeRevision }; ctx.attempt = null;
          preview.textContent = `Recorded on ${date.value}: ${money(response.result.recordedBalance)}. Adjustment: ${money(response.result.difference)}.`;
          ctx.error.textContent = '';
        } catch (error) { if (context === ctx) ctx.error.textContent = error.message; }
        finally { if (context === ctx && request === serial) { ctx.previewBusy = false; if (!ctx.busy && !ctx.uncertain) { compare.disabled = false; ctx.save.disabled = false; } } }
        });
        ctx.body.append(compare);
      }
      ctx.build = () => {
        if (!opening && (!comparison || comparison.signature !== signature())) throw Error('Compare the balance for these values before recording an adjustment.');
        return { method: opening ? 'finance.accounts.opening' : 'finance.accounts.reconcile', params: { accountId: a.id, date: date.value, amount: parseAmount(amount.value), reason: reason.value, ...(!opening ? { previewToken: comparison.token } : {}) } };
      };
      ctx.undo = saved => ({ method: 'finance.cashflow.void', params: { id: saved.id, reason: 'Undo balance entry' } });
    }
    function namedEditor(type, item) {
      const ctx = open(item ? `Edit ${type === 'accounts' ? 'account' : 'category'}` : `New ${type === 'accounts' ? 'account' : 'category'}`);
      ctx.sourceCatalog = type; ctx.sourceId = item?.id;
      const name = field(ctx.body, 'Name', 'name', item?.name || ''); name.required = true;
      const kind = type === 'accounts' ? select(ctx.body, 'Type', 'kind', [['cash', 'Cash'], ['bank', 'Bank'], ['wallet', 'Wallet'], ['broker', 'Broker cash']], item?.kind || 'cash') : null;
      const onBudget = kind ? field(ctx.body, 'Include cash in Budget', 'onBudget', '', 'checkbox') : null;
      if (onBudget) { onBudget.checked = item?.onBudget ?? (kind.value !== 'broker'); if (!item) kind.addEventListener('change', () => { onBudget.checked = kind.value !== 'broker'; }); ctx.body.append(el('p','For an account with history, change scope through Budget → Account scope to preview its effect.','finance-caption')); }
      ctx.build = () => ({ method: `finance.${type}.${item ? 'update' : 'create'}`, params: { ...(item ? { id: item.id } : {}), name: name.value, ...(kind ? { kind: kind.value, onBudget: onBudget.checked } : {}) } });
    }
    function manager(type) {
      const ctx = open(type === 'accounts' ? 'Accounts' : 'Categories'); ctx.save.hidden = true; ctx.cancel.textContent = 'Close';
      const data = type === 'accounts' ? accounts : categories;
      ctx.body.append(button(type === 'accounts' ? '+ New account' : '+ New category', () => namedEditor(type)));
      for (const item of data) {
        const row = el('div', undefined, 'finance-manage-row'); const copy = el('div'); copy.append(el('strong', item.name), el('p', type === 'accounts' ? `${money(item.balance)} · ${item.balanceStatus === 'tracked' ? 'Tracked balance · opening missing' : 'Recorded balance'}${item.archived ? ' · Archived' : ''}` : item.archived ? 'Archived' : item.system ? 'System category' : 'Expense category', 'muted'));
        const actions = el('div', undefined, 'finance-row-actions'); actions.append(button('Edit', () => namedEditor(type, item)));
        if (type === 'accounts' && !item.archived) actions.append(button('Opening', () => balanceEditor(item, true)), button('Reconcile', () => balanceEditor(item, false)));
        if (!item.system && item.id !== 'account-default') actions.append(button(item.archived ? 'Unarchive' : 'Archive', () => {
          const next = open(`${item.archived ? 'Unarchive' : 'Archive'} ${item.name}`, 'Save change'); next.body.append(el('p', 'Historical entries and balances are retained.')); next.build = () => ({ method: `finance.${type}.archive`, params: { id: item.id, archived: !item.archived } });
        }));
        row.append(copy, actions); ctx.body.append(row);
      }
    }
    async function ruleManager() {
      const snapshot = state, list = []; let revision = null;
      for (let offset = 0; offset !== null;) { const page = await client.query('finance.recurring.list', { offset, limit: 100 }); if (revision && (page.databaseEpoch !== revision.databaseEpoch || page.financeRevision !== revision.financeRevision)) throw Error('Finance changed while loading rules. Open this action again.'); revision = page; list.push(...page.result.items); offset = page.result.nextOffset; }
      if (disposed) return;
      openingSnapshot = snapshot; const ctx = open('Recurring drafts'); openingSnapshot = null; ctx.save.hidden = true; ctx.cancel.textContent = 'Close';
      ctx.body.append(el('p', 'Rules create due drafts. Income and expenses enter the ledger only after you record an occurrence.', 'muted'));
      ctx.body.append(button('+ Recurring income', () => entryEditor('income', null, {})), button('+ Recurring expense', () => entryEditor('expense', null, {})));
      for (const rule of list) { const row = el('div', undefined, 'finance-manage-row'); row.append(el('span', `${rule.name} · ${rule.frequency} · ${rule.active ? 'Active' : 'Paused'}`), button('Edit rule', () => entryEditor(rule.entry.kind, rule.entry, rule))); ctx.body.append(row); }
    }
    function render() {
      const result = state.result;
      container.replaceChildren(); container.classList.add('finance-cashflow');
      const summary = el('div', undefined, 'finance-summary');
      for (const [label, value] of [['Recorded cash', result.summary.totalCash], ['Period income', result.summary.income], ['Period net expenses', result.summary.expense]]) { const item = el('div'); item.append(el('span', label), el('strong', money(value))); summary.append(item); }
      container.append(summary, el('p', `Cash only · as of ${result.summary.asOf}. Balances include archived accounts. Period totals use dates, account and category; type and search filter the list.`, 'finance-caption'));
      if (accounts.some(a => a.negativeBalance)) container.append(el('p', 'Negative recorded balance. Check opening data or reconcile in Accounts.', 'finance-caption finance-balance-warning'));
      const actions = el('div', undefined, 'finance-toolbar');
      actions.append(button('+ Income', guarded(() => entryEditor('income')), 'finance-button finance-primary'), button('+ Expense', guarded(() => entryEditor('expense'))), button('Transfer', guarded(() => entryEditor('transfer'))), button('Accounts', guarded(() => manager('accounts'))), button('Categories', guarded(() => manager('categories'))), button('Recurring', run(async () => { await choices(); await ruleManager(); })));
      if (lastUndo) actions.append(button('Undo last change', () => actionDialog('Undo last change', lastUndo.method, lastUndo.params)));
      container.append(actions);
      const search = el('form', undefined, 'finance-filters');
      const month = field(search, 'Month', 'month', filters.from.slice(0, 7), 'month');
      month.addEventListener('change', () => { try { const range = monthRange(month.value); from.value = range.from; to.value = range.to; } catch (error) { report(error); } });
      const from = field(search, 'From', 'from', filters.from, 'date'); const to = field(search, 'To', 'to', filters.to, 'date');
      const account = select(search, 'Account', 'filterAccount', [['', 'All accounts'], ...accounts.map(a => [a.id, a.name])], filters.accountId || '');
      const cat = select(search, 'Category', 'filterCategory', [['', 'All categories'], ...categories.map(c => [c.id, c.name])], filters.categoryId || '');
      const kind = select(search, 'Type', 'filterKind', [['', 'All types'], ...['income', 'expense', 'transfer', 'refund', 'opening', 'adjustment', 'reversal'].map(k => [k, k[0].toUpperCase() + k.slice(1)])], filters.kind || '');
      const keyword = field(search, 'Search note / source / payee', 'keyword', filters.keyword, 'search');
      const history = field(search, 'Show change history', 'history', '', 'checkbox'); history.checked = filters.history;
      const apply = el('button', 'Apply filters', 'finance-button'); apply.type = 'submit'; search.append(apply);
      search.addEventListener('submit', event => { event.preventDefault(); Object.assign(filters, { from: from.value, to: to.value, keyword: keyword.value, history: history.checked, offset: 0 }); for (const [key, v] of [['accountId', account.value], ['categoryId', cat.value], ['kind', kind.value]]) v ? filters[key] = v : delete filters[key]; void refresh().catch(report); });
      container.append(search);
      const list = result.transactions;
      if (!list.items.length) container.append(el('p', list.total ? 'No entries on this page.' : 'No transactions match this range.', 'muted'));
      else {
        const scroll = el('div', undefined, 'finance-table-scroll'); const table = el('table', undefined, 'finance-table'); const thead = el('thead'); const tr = el('tr'); for (const label of ['Date / Type', 'Details', 'Amount (VND)', 'Actions']) tr.append(el('th', label)); thead.append(tr); table.append(thead); const tbody = el('tbody');
        for (const e of list.items) {
          const row = el('tr'); row.dataset.eventId = e.id;
          const date = el('td'); date.append(el('strong', e.date), el('span', e.kind + (e.status === 'reversed' ? ' · Reversed' : ''), 'finance-caption'));
          const detail = el('td'); detail.append(el('strong', e.source || e.payee || (e.kind === 'transfer' ? `${accountName(e.accountId)} → ${accountName(e.toAccountId)}` : accountName(e.accountId))));
          detail.append(el('span', e.splits?.map(l => `${categoryName(l.categoryId)} ${money(l.amount)}`).join(' / ') || e.note || '', 'finance-caption'));
          if (e.note && e.splits?.length) detail.append(el('span', e.note, 'finance-caption'));
          if (filters.history) {
            if (e.reason) detail.append(el('span', 'Reason: ' + e.reason, 'finance-caption'));
            detail.append(el('span', 'Recorded ' + e.createdAt + ' (UTC)', 'finance-caption'));
          }
          const value = el('td', money(e.amount), 'finance-number'); const tools = el('td'); const buttons = el('div', undefined, 'finance-row-actions');
          if (e.assetId || e.kind.startsWith('trade_')) { buttons.append(button('Open Portfolio', () => navigate?.('portfolio'))); }
          else if (e.debtId || e.kind.startsWith('debt_')) { buttons.append(button('Open Debts', () => navigate?.('debts'))); }
          else if (e.kind !== 'reversal' && e.status !== 'reversed') {
            buttons.append(button('Edit', guarded(() => entryEditor(e.kind, e))));
            if (e.splits?.length) buttons.append(button('Refund', guarded(() => refundEditor(e))));
            buttons.append(button('Void', () => actionDialog('Void transaction', 'finance.cashflow.void', { id: e.id, reason: '' }, () => ({ method: 'finance.cashflow.restore', params: { id: e.id, reason: 'Undo void' } }))));
          } else if (e.status === 'reversed') buttons.append(button('Restore', () => actionDialog('Restore transaction', 'finance.cashflow.restore', { id: e.id, reason: '' }, saved => ({ method: 'finance.cashflow.void', params: { id: saved.id, reason: 'Undo restore' } }))));
          tools.append(buttons); row.append(date, detail, value, tools); tbody.append(row);
        }
        table.append(tbody); scroll.append(table); container.append(scroll);
      }
      const paging = el('div', undefined, 'finance-pagination');
      const prev = button('Previous', run(async () => { filters.offset = Math.max(0, filters.offset - filters.limit); await refresh(); })); prev.disabled = filters.offset === 0;
      const next = button('Next', run(async () => { filters.offset = list.nextOffset; await refresh(); })); next.disabled = list.nextOffset === null;
      paging.append(el('span', `${list.total} entries · ${filters.history ? 'Audited history' : 'Current entries'}`, 'muted'), prev, next); container.append(paging);
      const due = result.recurring;
      if (due?.total) {
        const section = el('section', undefined, 'finance-due'); section.append(el('h3', `Due drafts (${due.total})`));
        const items = el('div'); section.append(items);
        function addDue(entries) { for (const d of entries) { const row = el('div', undefined, 'finance-manage-row'); row.append(el('span', `${d.date} · ${d.name} · ${money(d.entry.amount)}`), button('Record occurrence', () => actionDialog('Record due draft', 'finance.recurring.confirm', { ruleId: d.ruleId, date: d.date }, saved => ({ method: 'finance.cashflow.void', params: { id: saved.id, reason: 'Undo occurrence' } })))); items.append(row); } }
        addDue(due.items); let offset = due.nextOffset;
        const more = button('More due drafts', run(async () => { const response = await client.query('finance.recurring.due', { offset, limit: 20 }); addDue(response.result.items); offset = response.result.nextOffset; more.hidden = offset === null; })); more.hidden = offset === null; section.append(more); container.append(section);
      }
    }
    function staleDraft(ctx, previous) {
      ctx.stale = true;
      if (ctx.staleNotice) return;
      const notice = el('section', undefined, 'finance-draft-stale');
      const message = el('p', 'Draft is stale. Finance changed in another writer. Your input has been kept.');
      message.id = 'finance-cashflow-stale-message'; message.setAttribute('role', 'status'); ctx.form.setAttribute('aria-describedby', message.id);
      const comparison = el('p', '', 'finance-caption');
      const accept = button('Use latest revision', () => {
        if (context !== ctx || ctx.busy || ctx.uncertain) return;
        if (!ctx.compared || ctx.compared.financeRevision !== state.financeRevision) { comparison.textContent = 'Finance changed again. Compare the latest data.'; return; }
        ctx.guards = { expectedDatabaseEpoch: ctx.compared.databaseEpoch, ifRevision: ctx.compared.financeRevision };
        ctx.attempt = null; ctx.stale = false; ctx.error.textContent = ''; notice.remove(); ctx.staleNotice = null; ctx.form.removeAttribute('aria-describedby'); ctx.save.focus();
      }); accept.disabled = true;
      const compare = button('Compare latest data', async () => {
        if (context !== ctx || ctx.busy || ctx.uncertain || ctx.previewBusy) return;
        compare.disabled = true; accept.disabled = true;
        try {
          const current = await client.query('finance.cashflow.workspace', filters);
          let source = null;
          if (ctx.sourceId) {
            source = await client.query(ctx.sourceCatalog ? `finance.${ctx.sourceCatalog}.list` : 'finance.cashflow.get', { id: ctx.sourceId, ...(ctx.sourceCatalog && ctx.sourceCatalog !== 'recurring' ? { includeArchived: true } : {}) });
            if (ctx.sourceCatalog) source = { ...source, result: source.result.items[0] };
          }
          if (disposed || context !== ctx || ctx.busy || ctx.uncertain) return;
          if (current.databaseEpoch !== ctx.guards.expectedDatabaseEpoch || source && (source.databaseEpoch !== current.databaseEpoch || source.financeRevision !== current.financeRevision)) throw Error('Finance changed while comparing. Reload Finance before continuing.');
          if (state.financeRevision > current.financeRevision) throw Error('Finance changed again. Compare the latest data.');
          state = current; ctx.compared = current;
          comparison.textContent = `Recorded cash: ${money(previous.result.summary.totalCash)} → ${money(current.result.summary.totalCash)}.` + (ctx.sourceCatalog ? ` Saved ${ctx.sourceCatalog}: ${source?.result?.name || 'Unavailable'} · ${source?.result?.kind || source?.result?.frequency || ''}. Review your draft values above.` : source ? ` Saved transaction: ${money(source.result.amount)} · ${source.result.status}. Your draft values are above.` : ' Review your draft against the refreshed balances.');
          render(); accept.disabled = false;
        } catch (error) { if (context === ctx) comparison.textContent = error.message; }
        finally { if (context === ctx) compare.disabled = false; }
      });
      notice.append(message, comparison, compare, accept); ctx.body.append(notice); ctx.staleNotice = notice;
    }
    async function refresh(hint) {
      if (disposed) return;
      if (dialog.open) {
        const ctx = context;
        if (!hint || ctx?.busy || ctx?.uncertain || ctx?.previewBusy || hint.financeRevision === ctx?.guards.ifRevision) return;
        const token = ++generation, previous = state, current = await client.query('finance.cashflow.workspace', filters);
        if (disposed || token !== generation || context !== ctx || !dialog.open || current.databaseEpoch !== ctx.guards.expectedDatabaseEpoch || ctx.busy || ctx.uncertain) return;
        state = current; render();
        if (current.financeRevision !== ctx.guards.ifRevision && ctx.build) { staleDraft(ctx, previous); status.textContent = 'Draft is stale. Compare the latest data; your input has been kept.'; }
        return;
      }
      const token = ++generation; status.textContent = 'Loading cash flow…'; container.setAttribute('aria-busy', 'true');
      try {
        const response = await client.query('finance.cashflow.workspace', filters);
        if (disposed || token !== generation) return;
        state = response; accounts = mergeChoices(accounts, response.result.accounts.items); categories = mergeChoices(categories, response.result.categories.items);
        render(); status.textContent = 'Balances are calculated from recorded journal entries.';
      } finally { if (!disposed && token === generation) container.setAttribute('aria-busy', 'false'); }
    }
    return { refresh, canLeave: () => !context?.busy && !context?.uncertain,
      async openAction(action) { await choices(); if (disposed) return; if (['income','expense','transfer'].includes(action)) entryEditor(action); else if (action === 'accounts') manager('accounts'); },
      dispose() { disposed = true; generation++; dialog.close(); dialog.remove(); container.classList.remove('finance-cashflow'); } };
  }
  const api = { parseAmount, formatMoney, validateSplits, monthRange, businessDate, mount };
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
  if (root) root.FinanceCashflow = api;
})(typeof window === 'undefined' ? null : window);

(function (root) {
  'use strict';
  function shiftDecimal(value, places) {
    const raw = String(value).trim();
    if (!/^-?\d+(\.\d+)?$/.test(raw) || raw.length > 100) throw Error('Enter a decimal number without separators or exponents.');
    const negative = raw.startsWith('-'); const [whole, fraction = ''] = raw.replace(/^-/, '').split('.');
    const digits = whole + fraction; const position = whole.length + places;
    let output = position <= 0 ? '0.' + '0'.repeat(-position) + digits : position >= digits.length ? digits + '0'.repeat(position - digits.length) : digits.slice(0, position) + '.' + digits.slice(position);
    let [w, f = ''] = output.split('.'); w = BigInt(w).toString(); f = f.replace(/0+$/, '');
    output = w + (f ? '.' + f : ''); return negative && output !== '0' ? '-' + output : output;
  }
  const percentToDecimal = value => shiftDecimal(value, -2);
  const decimalToPercent = value => shiftDecimal(value, 2);
  function formatPercent(value) {
    if (value == null) return 'N/A';
    const p = decimalToPercent(value); const [whole, fraction = ''] = p.split('.');
    const tail = fraction.slice(0, 2).replace(/0+$/, '');
    return whole + (tail ? '.' + tail : '') + '%';
  }
  function goalPayload(v) {
    const cash = root?.FinanceCashflow || require('./finance-cashflow.js');
    const monthlySpending = cash.parseAmount(v.monthlySpending), monthlyContribution = cash.parseAmount(v.monthlyContribution || '0');
    if (BigInt(monthlySpending) < 0n || BigInt(monthlyContribution) < 0n) throw Error('Spending and contributions cannot be negative.');
    const target = v.targetMode === 'year' ? { targetYear: Number(v.targetYear) } : v.targetMode === 'horizon' ? { horizonYears: Number(v.horizonYears) } : { targetDate: v.targetDate };
    return { monthlySpending, baselineDate: v.baselineDate, ...target, inflation: percentToDecimal(v.inflation), withdrawalRate: percentToDecimal(v.withdrawalRate), expectedReturn: percentToDecimal(v.expectedReturn || '0'), monthlyContribution, eligibleAccountIds: v.eligibleAccountIds ?? null };
  }
  function mount({ container, status, client, mode = 'overview', navigate }) {
    const doc = container.ownerDocument, cash = root.FinanceCashflow, money = cash.formatMoney;
    let state, disposed = false, generation = 0, ctx = null, dialogContext = null, wizard = false, draft = {}, step = 0, preview = null, previewPayload = null;
    let dataTools = null;
    const dialog = doc.createElement('dialog'); dialog.className = 'finance-dialog'; dialog.setAttribute('aria-labelledby', 'finance-goal-dialog-title'); doc.body.append(dialog);
    container.classList.add('finance-overview');
    function el(tag, text, className) { const n = doc.createElement(tag); if (text !== undefined) n.textContent = text; if (className) n.className = className; return n; }
    function button(label, fn, primary = false) { const b = el('button', label, 'finance-button' + (primary ? ' finance-primary' : '')); b.type = 'button'; b.addEventListener('click', () => { Promise.resolve().then(fn).catch(report); }); return b; }
    function report(error) { status.textContent = error.message || 'Finance could not complete this action.'; }
    function field(body, label, name, value = '', type = 'text') { const wrap = el('label', undefined, 'finance-field'); wrap.append(el('span', label)); const n = el('input'); n.type = type; n.name = name; n.value = value ?? ''; n.maxLength = 200; wrap.append(n); body.append(wrap); return n; }
    function select(body, label, name, values, value) { const wrap = el('label', undefined, 'finance-field'); wrap.append(el('span', label)); const n = el('select'); n.name = name; for (const [v, label] of values) { const o = el('option', label); o.value = v; n.append(o); } n.value = value; wrap.append(n); body.append(wrap); return n; }
    function section(title) { const s = el('section', undefined, 'finance-section'); s.append(el('h3', title)); container.append(s); return s; }
    function totals(parent, items) { const grid = el('div', undefined, 'finance-summary'); for (const [label, value] of items) { const item = el('div'); item.append(el('span', label), el('strong', value)); grid.append(item); } parent.append(grid); }
    function guards(response = state) { return { expectedDatabaseEpoch: response.databaseEpoch, ifRevision: response.financeRevision }; }
    function lock(c, value) { c.form.querySelectorAll('input,select,button').forEach(n => { n.disabled = value; }); }
    function formContext(parent, title, onCancel, saveLabel = 'Save') {
      const form = el('form'); const header = el('header'); const h = el('h2', title); if (parent === dialog) h.id = 'finance-goal-dialog-title'; header.append(h);
      const body = el('div', undefined, 'finance-dialog-body'), error = el('p', '', 'finance-form-error'); error.setAttribute('role', 'alert');
      const footer = el('footer'); const save = el('button', saveLabel, 'finance-button finance-primary'); save.type = 'submit';
      const cancel = button(parent === dialog ? 'Cancel' : 'Skip setup', onCancel); footer.append(cancel, save); form.append(header, body, error, footer); parent.replaceChildren(form);
      const c = { form, body, error, footer, save, cancel, guards: guards(), busy: false, uncertain: false, composing: false, attempt: null, previewGeneration: 0 };
      ctx = c;
      form.addEventListener('compositionstart', () => { c.composing = true; }); form.addEventListener('compositionend', () => { c.composing = false; });
      form.addEventListener('keydown', e => { if (e.key === 'Enter' && (c.composing || e.isComposing || e.keyCode === 229)) e.preventDefault(); });
      form.addEventListener('submit', e => { e.preventDefault(); if (!c.composing && !c.busy && !c.uncertain) Promise.resolve().then(() => c.submit?.()).catch(error => { c.error.textContent = error.message; }); });
      return c;
    }
    async function load() { const response = await client.query('finance.overview'); if (!disposed) state = response; return response; }
    function offerRefresh(c) {
      if (c.refresh) return;
      c.refresh = button('Refresh data', async () => {
        const r = await load(); if (disposed || ctx !== c) return;
        c.guards = guards(r); c.attempt = null; c.preview = null;
        c.error.textContent = 'Data refreshed. Preview and review your draft before saving.';
      }); c.footer.append(c.refresh);
    }
    async function write(c, method, params, done, retry = false) {
      if (ctx !== c || c.busy || (c.uncertain && !retry)) return;
      c.error.textContent = ''; c.busy = true; c.previewGeneration++; lock(c, true);
      try {
        if (!retry) {
          const signature = JSON.stringify({ method, params });
          if (!c.attempt || signature !== c.attempt.signature) c.attempt = { method, params, signature, guards: { ...c.guards, requestId: crypto.randomUUID() } };
          c.done = done;
        }
        const a = c.attempt; const response = await client.mutate(a.method, a.params, a.guards);
        if (disposed || ctx !== c) return;
        c.guards = guards(response); c.busy = false; c.uncertain = false;
        await c.done(response);
      } catch (error) {
        if (disposed || ctx !== c) return; c.busy = false;
        if (['outcome_unknown', 'reconciliation_required'].includes(error.code)) {
          c.uncertain = true; c.error.textContent = 'The save result is unknown. Check this request before retrying.';
          if (!c.check) {
            c.check = button('Check save', async () => {
              c.check.disabled = true;
              try {
                const a = c.attempt; const r = await client.query('finance.requests.get', { requestId: a.guards.requestId, expectedDatabaseEpoch: a.guards.expectedDatabaseEpoch });
                if (disposed || ctx !== c) return;
                if (r.result.found) { c.uncertain = false; c.guards = guards(r.result.response); await c.done(r.result.response); }
                else { c.error.textContent = 'No committed receipt yet. Check again or retry the same save.'; c.retry.hidden = false; }
              } catch (e) { c.error.textContent = e.message; } finally { c.check.disabled = false; }
            });
            c.retry = button('Retry same save', () => { c.retry.hidden = true; return write(c, null, null, null, true); }); c.retry.hidden = true;
            c.footer.append(c.check, c.retry);
          }
          c.check.disabled = false;
        } else {
          c.uncertain = false; lock(c, false); c.error.textContent = error.message;
          if (['stale_revision', 'stale_database_epoch'].includes(error.code)) offerRefresh(c);
        }
      }
    }
    function open(title, label) {
      const focus = doc.activeElement; const c = formContext(dialog, title, () => { if (!c.busy && !c.uncertain) dialog.close(); }, label);
      c.focus = focus; dialogContext = c; dialog.showModal(); queueMicrotask(() => c.body.querySelector('input,select')?.focus()); return c;
    }
    dialog.addEventListener('cancel', e => { if (ctx?.busy || ctx?.uncertain) e.preventDefault(); });
    dialog.addEventListener('close', () => {
      if (dialog.open || ctx !== dialogContext) return;
      const old = ctx; ctx = null; old?.focus?.isConnected && old.focus.focus();
      if (wizard && !disposed) render();
      else if (!disposed) void refresh().catch(report);
    });
    async function finishDialog() { dialog.close(); ctx = null; await load(); if (!disposed) { render(); status.textContent = 'Saved.'; } }
    function goalFields(c, values = {}) {
      const b = c.body, form = el('div', undefined, 'finance-form-grid'); b.append(form);
      const fields = {};
      fields.monthlySpending = field(form, 'Minimum monthly spending (VND)', 'monthlySpending', values.monthlySpending || ''); fields.monthlySpending.inputMode = 'numeric'; fields.monthlySpending.required = true;
      fields.baselineDate = field(form, 'Spending baseline date', 'baselineDate', cash.businessDate(), 'date'); fields.baselineDate.max = cash.businessDate(); fields.baselineDate.required = true;
      fields.targetMode = select(form, 'Target format', 'targetMode', [['date', 'Exact date'], ['year', 'Year (December 31)'], ['horizon', 'Years from baseline']], values.targetMode === 'year' ? 'year' : values.targetDate ? 'date' : 'horizon');
      fields.targetDate = field(form, 'Target date', 'targetDate', values.targetDate || '', 'date');
      fields.targetYear = field(form, 'Target year · effective December 31', 'targetYear', values.targetDate?.slice(0, 4) || '', 'number');
      fields.horizonYears = field(form, 'Horizon in years (1–100)', 'horizonYears', values.horizonYears || '20', 'number'); fields.horizonYears.min = '1'; fields.horizonYears.max = '100';
      const presets = el('div', undefined, 'finance-toolbar'); for (const year of [5, 10, 15, 20, 30]) presets.append(button(String(year) + ' years', () => { fields.targetMode.value = 'horizon'; fields.horizonYears.value = year; visibility(); })); b.append(presets);
      function visibility() { for (const [key, kind] of [['targetDate', 'date'], ['targetYear', 'year'], ['horizonYears', 'horizon']]) { fields[key].parentElement.hidden = fields.targetMode.value !== kind; fields[key].required = fields.targetMode.value === kind; } c.preview = null; }
      fields.targetMode.addEventListener('change', visibility); visibility();
      fields.inflation = field(form, 'Expected annual inflation (%)', 'inflation', values.inflation ?? '4.5');
      fields.withdrawalRate = field(form, 'Assumed annual withdrawal (%)', 'withdrawalRate', values.withdrawalRate ?? '4');
      fields.expectedReturn = field(form, 'Expected annual return (%)', 'expectedReturn', values.expectedReturn ?? '10');
      fields.monthlyContribution = field(form, 'End-of-month contribution (VND)', 'monthlyContribution', values.monthlyContribution || '0'); fields.monthlyContribution.inputMode = 'numeric';
      b.append(el('p', 'Assumptions for simulation. Defaults are editable examples, not verified returns or a promise of a safe withdrawal rate.', 'finance-caption'));
      return { fields, read: () => Object.fromEntries(Object.entries(fields).map(([k, n]) => [k, n.value])) };
    }
    function fiSummary(parent, fi) {
      totals(parent, [['Target in today’s money', money(fi.todayTarget)], ['Nominal target · ' + fi.targetDate, money(fi.futureTarget)], ['Recorded eligible assets', money(fi.eligibleNetAssets)]]);
      parent.append(el('p', `${formatPercent(fi.progress)} of today’s target · Shortfall ${money(fi.shortfall)}${fi.overdue ? ' · Target overdue' : ''}`, 'finance-caption'));
      const progress = el('progress'); progress.max = 10000; progress.value = fi.displayProgress == null ? 0 : Number(shiftDecimal(fi.displayProgress, 4).split('.')[0]); progress.setAttribute('aria-label', 'FI progress, recorded eligible assets less outstanding debt once'); parent.append(progress);
      const details = el('details'); details.append(el('summary', 'Formula and assumptions'), el('p', fi.formula, 'finance-caption'), el('p', `Baseline ${fi.baselineDate} · inflation ${formatPercent(fi.assumptions.inflation)} · withdrawal ${formatPercent(fi.assumptions.withdrawalRate)} · expected return ${formatPercent(fi.assumptions.expectedReturn)}`, 'finance-caption')); parent.append(details);
    }
    async function editGoal() {
      const g = state.result.settings.goal, c = open(g ? 'Edit FI goal' : 'Set FI goal', 'Save goal');
      const values = g ? { ...g, monthlySpending: state.result.fi?.monthlySpending || g.monthlySpending, inflation: decimalToPercent(g.inflation), withdrawalRate: decimalToPercent(g.withdrawalRate), expectedReturn: decimalToPercent(g.expectedReturn) } : {};
      const controls = goalFields(c, values);
      const accounts = el('fieldset'); accounts.append(el('legend', 'Cash included in FI'));
      const all = field(accounts, 'All cash accounts, including new accounts', 'allEligible', '', 'checkbox'); all.checked = !g?.eligibleAccountIds;
      c.body.append(accounts); const checkboxes = [];
      for (let offset = 0; offset !== null;) {
        const r = await client.query('finance.accounts.list', { includeArchived: true, offset, limit: 100 }); if (disposed || ctx !== c) return;
        for (const a of r.result.items) { const input = field(accounts, a.name + (a.archived ? ' (archived)' : ''), 'eligibleAccount', a.id, 'checkbox'); input.checked = g?.eligibleAccountIds?.includes(a.id) ?? true; input.disabled = all.checked; checkboxes.push(input); }
        offset = r.result.nextOffset;
      }
      all.addEventListener('change', () => { checkboxes.forEach(n => { n.disabled = all.checked; }); c.preview = null; });
      function payload() { return goalPayload({ ...controls.read(), eligibleAccountIds: all.checked ? null : checkboxes.filter(n => n.checked).map(n => n.value) }); }
      const result = el('div', undefined, 'finance-preview'); c.body.append(result);
      const compare = button('Preview changes', async () => {
        const token = ++c.previewGeneration, p = payload(); c.save.disabled = true; c.previewBusy = true; c.preview = null;
        try { const r = await client.query('finance.goals.preview', { goal: p }); if (ctx !== c || disposed || token !== c.previewGeneration || c.busy) return; c.preview = { signature: JSON.stringify(p), response: r }; result.replaceChildren(); if (state.result.fi) result.append(el('p', 'Previous target in today’s money: ' + money(state.result.fi.todayTarget), 'finance-caption')); fiSummary(result, r.result.fi); }
        catch (e) { c.error.textContent = e.message; }
        finally { if (ctx === c && token === c.previewGeneration && !c.busy) { c.previewBusy = false; c.save.disabled = false; } }
      }); c.footer.prepend(compare);
      c.form.addEventListener('input', () => { c.preview = null; result.replaceChildren(); });
      c.submit = () => { if (c.previewBusy) return; const p = payload(); if (!c.preview || c.preview.signature !== JSON.stringify(p)) throw Error('Preview changes before saving this goal.'); if (c.preview.response.databaseEpoch !== c.guards.expectedDatabaseEpoch || c.preview.response.financeRevision !== c.guards.ifRevision) { offerRefresh(c); throw Error('Finance changed. Refresh data, then preview again.'); } return write(c, 'finance.goals.save', p, finishDialog); };
      c.body.append(el('p', 'Saving adds a goal version. Cash entries and historical execution prices or FX stay as recorded.', 'finance-caption'));
    }
    function editProfile() {
      const p = state.result.settings, c = open('Finance profile');
      const name = field(c.body, 'Display name', 'displayName', p.displayName), year = field(c.body, 'Year of birth (optional)', 'birthYear', p.birthYear, 'number');
      const fx = field(c.body, 'Manual USD/VND (optional)', 'manualUsdVnd', p.manualUsdVnd);
      c.body.append(el('p', 'Enter the VND value of 1 USD. This is a manual valuation assumption, not a verified live exchange rate. Leave blank for unconfigured. Provider connections are added with market data.', 'finance-caption'));
      c.submit = () => write(c, 'finance.settings.update', { displayName: name.value, birthYear: year.value ? Number(year.value) : null, manualUsdVnd: fx.value ? shiftDecimal(fx.value, 0) : null }, finishDialog);
    }
    async function resetAssumptions() {
      await editGoal(); if (!ctx || disposed) return;
      for (const [key, value] of [['inflation', '4.5'], ['withdrawalRate', '4'], ['expectedReturn', '10']]) ctx.form.elements[key].value = value;
      ctx.error.textContent = 'Defaults restored in this draft. Preview their effect before saving.';
    }
    async function history() {
      const c = open('Goal history'); c.save.hidden = true; let offset = 0;
      const more = button('More versions', async () => { const r = await client.query('finance.goals.history', { offset, limit: 20 }); if (disposed || ctx !== c) return; for (const item of r.result.items) { const row = el('div', undefined, 'finance-manage-row'); row.append(el('p', `Version ${item.version} · baseline ${item.goal.baselineDate} · ${money(item.goal.monthlySpending)} / month · target ${item.goal.targetDate} · ${item.createdAt}`)); c.body.append(row); } offset = r.result.nextOffset; more.hidden = offset == null; }); c.footer.prepend(more); more.click();
    }
    function wizardDefaults() { return { monthlySpending: '', horizonYears: '20', inflation: '4.5', withdrawalRate: '4', ...draft }; }
    function wizardGoal() { return goalPayload({ ...wizardDefaults(), baselineDate: draft.baselineDate || cash.businessDate(), targetMode: 'horizon', expectedReturn: '10', monthlyContribution: '0' }); }
    async function saveStep(c, next, statusName = 'in_progress') { return write(c, 'finance.onboarding.save', { step: next, status: statusName, draft }, async () => { await load(); if (disposed) return; step = next; ctx = null; wizard = statusName === 'in_progress'; render(); }); }
    function showWizard() {
      container.replaceChildren(); const box = el('section', undefined, 'finance-wizard'); container.append(box);
      const titles = ['Welcome to Finance', 'Your financial independence goal', 'Your goal, at two dates', 'Start with your cash', 'Ready when you are'];
      const c = formContext(box, titles[step], () => { if (c.capture) c.capture(); return saveStep(c, step, 'skipped'); }, ['Continue', 'Preview goal', 'Use this goal', 'Continue', 'Open overview'][step]);
      c.body.append(el('p', `SETUP · STEP ${step + 1} OF 5`, 'finance-eyebrow'));
      if (step === 0) c.body.append(el('p', 'Build a picture of your recorded money and a goal in today’s purchasing power. You can skip now and resume from Overview.'));
      if (step === 1) {
        const values = wizardDefaults(); const inputs = {};
        inputs.monthlySpending = field(c.body, 'Minimum monthly spending (VND)', 'monthlySpending', values.monthlySpending); inputs.monthlySpending.inputMode = 'numeric'; inputs.monthlySpending.required = true;
        inputs.horizonYears = field(c.body, 'Horizon in years (1–100)', 'horizonYears', values.horizonYears, 'number'); inputs.horizonYears.min = '1'; inputs.horizonYears.max = '100'; inputs.horizonYears.required = true;
        const presets = el('div', undefined, 'finance-toolbar'); for (const y of [5, 10, 15, 20, 30]) presets.append(button(y + ' years', () => { inputs.horizonYears.value = y; })); c.body.append(presets);
        inputs.inflation = field(c.body, 'Expected annual inflation (%)', 'inflation', values.inflation); inputs.withdrawalRate = field(c.body, 'Assumed annual withdrawal (%)', 'withdrawalRate', values.withdrawalRate);
        c.body.append(el('p', 'These are editable simulation assumptions. The target date is fixed from the setup date, with February 29 clamped in a non-leap year.', 'finance-caption'));
        c.capture = () => { draft = { baselineDate: draft.baselineDate || cash.businessDate(), ...Object.fromEntries(Object.entries(inputs).map(([key, n]) => [key, n.value])) }; };
      }
      if (step === 2) {
        const holder = el('div'); c.body.append(holder); c.save.disabled = true;
        const p = wizardGoal(); client.query('finance.goals.preview', { goal: p }).then(r => { if (disposed || ctx !== c || c.busy) return; preview = r; previewPayload = p; fiSummary(holder, r.result.fi); c.save.disabled = false; }).catch(e => { if (ctx === c) c.error.textContent = e.message; });
      }
      if (step === 3) {
        c.body.append(el('p', 'Add a real cash opening balance, enter it later, or explicitly start at zero. Opening balances are equity, never income. Investment openings are available in Portfolio.'));
        c.body.append(button('Add cash balance', () => opening(false)), button('Start from zero', () => opening(true)), button('Enter later', () => saveStep(c, 4)));
      }
      if (step === 4) c.body.append(el('p', 'Your goal and setup progress are saved. Overview shows the scope of recorded data; you can edit your goal and assumptions in Finance Settings.'));
      if (step > 0) c.footer.prepend(button('Back', () => { c.capture?.(); return saveStep(c, step - 1); }));
      c.submit = async () => {
        c.capture?.();
        if (step === 1) {
          c.busy = true; lock(c, true);
          try { await client.query('finance.goals.preview', { goal: wizardGoal() }); }
          finally { if (!disposed && ctx === c) { c.busy = false; lock(c, false); } }
          if (disposed || ctx !== c) return;
        }
        if (step === 2) { if (!preview) throw Error('Wait for the goal preview.'); return write(c, 'finance.goals.save', { ...previewPayload, onboardingStep: 3 }, async () => { await load(); if (!disposed) { step = 3; ctx = null; render(); } }); }
        return saveStep(c, Math.min(4, step + 1), step === 4 ? 'completed' : 'in_progress');
      };
      status.textContent = 'Setup is optional. Each completed step is saved.';
    }
    function opening(zero) {
      const c = open(zero ? 'Start cash from zero' : 'Opening cash balance', 'Record opening');
      const amount = field(c.body, 'Opening balance (VND)', 'amount', zero ? '0' : ''); amount.required = true; amount.inputMode = 'numeric';
      const date = field(c.body, 'Opening date · on or before your first entry', 'date', cash.businessDate(), 'date'); date.max = cash.businessDate(); date.required = true;
      c.body.append(el('p', 'This sets the opening of Tài Khoản. If an opening already exists, use Accounts in Cash flow to reconcile instead.', 'finance-caption'));
      c.submit = () => write(c, 'finance.accounts.opening', { accountId: 'account-default', amount: cash.parseAmount(amount.value), date: date.value }, async () => { dialog.close(); ctx = null; await load(); if (!disposed) { render(); status.textContent = 'Opening saved. Continue or add other accounts in Cash flow.'; } });
    }
    function chart(parent, title, points, series) {
      if (points.length < 2) return;
      const figure = el('figure', undefined, 'finance-chart'); figure.append(el('figcaption', title));
      let lo = 0n, hi = 1n; for (const p of points) for (const [key] of series) { const n = BigInt(p[key]); if (n < lo) lo = n; if (n > hi) hi = n; }
      const ns = 'http://www.w3.org/2000/svg', svg = doc.createElementNS(ns, 'svg'); svg.setAttribute('viewBox', '0 0 600 180'); svg.setAttribute('role', 'img'); svg.setAttribute('aria-label', title + ' in VND; values in the table below.');
      series.forEach(([key, name], index) => { const line = doc.createElementNS(ns, 'polyline'); line.setAttribute('points', points.map((p, i) => `${10 + i * 580 / (points.length - 1)},${165 - Number((BigInt(p[key]) - lo) * 150000n / (hi - lo)) / 1000}`).join(' ')); line.setAttribute('class', 'finance-series-' + index); line.setAttribute('fill', 'none'); line.setAttribute('stroke-width', '2'); if (index) line.setAttribute('stroke-dasharray', '6 4'); svg.append(line); });
      figure.append(el('p', `${money(hi)} · top / ${money(lo)} · bottom`, 'finance-caption'), svg, el('p', `${points[0].date || points[0].month} → ${points.at(-1).date || points.at(-1).month} · ` + series.map(([, name], i) => name + (i ? ' (dashed)' : ' (solid)')).join(' · '), 'finance-caption')); parent.append(figure);
    }
    function table(parent, headers, rows) { const scroll = el('div', undefined, 'finance-table-scroll'), table = el('table', undefined, 'finance-table'); const head = el('thead'), tr = el('tr'); for (const h of headers) { const th = el('th', h); th.scope = 'col'; tr.append(th); } head.append(tr); const body = el('tbody'); for (const row of rows) { const tr = el('tr'); row.forEach((value, i) => tr.append(el('td', value, i ? 'finance-number' : ''))); body.append(tr); } table.append(head, body); scroll.append(table); parent.append(scroll); }
    function render() {
      if (disposed) return;
      if (wizard) { showWizard(); return; }
      ctx = null; dataTools?.dispose(); dataTools = null; container.replaceChildren(); const r = state.result;
      if (mode === 'settings') {
        container.append(el('p', 'FINANCE SETTINGS', 'finance-eyebrow'), el('h2', 'Your goals and assumptions'));
        const profile = section('Profile'); const p = r.settings;
        profile.append(el('p', p.displayName || 'No display name yet'), el('p', p.birthYear ? `Year of birth ${p.birthYear} · approximately ${Number(cash.businessDate().slice(0, 4)) - p.birthYear} years old` : 'Year of birth is optional.', 'finance-caption'), el('p', p.manualUsdVnd ? `Manual USD/VND: ${p.manualUsdVnd} VND per USD` : 'USD/VND is unconfigured.', 'finance-caption'), button('Edit profile', editProfile));
        const goal = section('Financial independence'); if (r.fi) fiSummary(goal, r.fi); else goal.append(el('p', r.fiError ? 'FI calculation unavailable: ' + r.fiError.message : 'No goal has been saved.'));
        if (r.projectionError) goal.append(el('p', 'Projection unavailable: ' + r.projectionError.message, 'finance-caption'));
        const tools = el('div', undefined, 'finance-toolbar'); tools.append(button('Edit goal', editGoal), button('Goal history', history)); if (p.goal) tools.append(button('Reset assumptions…', resetAssumptions)); goal.append(tools);
        if (root.FinanceDataTools) dataTools = root.FinanceDataTools.mount({ container, status, client, navigate, initialSnapshot: state });
      } else {
        container.append(el('p', 'YOUR FINANCES', 'finance-eyebrow'), el('h2', 'Financial overview'));
        const setup = r.settings.onboarding; if (setup.status !== 'completed') container.append(button('Resume setup', () => { wizard = true; step = setup.step; draft = { ...setup.draft }; render(); }));
        const scope = el('p', r.coverage.message, 'finance-notice'); container.append(scope);
        totals(container, [[r.portfolio?.summary.totalStatus==='partial'?'Recorded assets · partial subtotal':'Recorded assets', money(r.metrics.recordedAssets)], [r.portfolio?.summary.totalStatus==='partial'?'Recorded net worth · partial subtotal':'Recorded net worth', money(r.metrics.recordedNetWorth)], ['Total debt', r.metrics.totalDebt==null?'Not recorded yet':money(r.metrics.totalDebt)]]);
        const flow = section('Cash flow · ' + r.range.from + ' to ' + r.range.to);
        totals(flow, [['Earned cash income', money(r.summary.income)], ['Consumption', money(r.summary.expense)], ['Net cash movement', money(r.summary.netCashflow)]]);
        flow.append(el('p', `Savings rate ${formatPercent(r.metrics.savingsRate)} · Surplus ${money(r.metrics.savingsSurplus)} · Ready to assign: ${r.metrics.moneyAvailable == null ? 'Not available' : money(r.metrics.moneyAvailable)}`, 'finance-caption'));
        totals(flow, Object.entries(r.metrics.incomeGroups).map(([key, n]) => [key[0].toUpperCase() + key.slice(1) + ' income', money(n)]));
        const quick = el('div', undefined, 'finance-toolbar'); for (const [label, action] of [['+ Income', 'income'], ['+ Expense', 'expense'], ['Transfer', 'transfer']]) quick.append(button(label, () => navigate('cashflow', action)));
        for (const [label, action] of [['Add asset','asset'], ['Record trade','trade']]) quick.append(button(label, () => navigate('portfolio', action))); container.append(quick);
        const fi = section('Financial independence'); if (r.fi) fiSummary(fi, r.fi); else fi.append(el('p', r.fiError ? 'FI calculation unavailable: ' + r.fiError.message : 'Set a monthly spending baseline to see your FI target. No progress is estimated without a goal.'));
        if (r.projectionError) fi.append(el('p', 'Projection unavailable: ' + r.projectionError.message, 'finance-caption'));
        fi.append(button(r.fi ? 'Edit FI goal' : 'Set FI goal', editGoal));
        const actual = section('Actual recorded history · past 12 months'); if (!r.history.length) actual.append(el('p', 'No entries in the past 12 months. Older entries remain in Cash flow.', 'finance-caption'));
        else { chart(actual, 'Recorded net worth at month end · partial when prices are missing', r.history, [['recordedNetWorth', 'Recorded net worth']]); chart(actual, 'Actual cash income and consumption · monthly VND', r.history, [['income','Income'],['expense','Consumption']]); table(actual, ['Month', 'Income', 'Passive income', 'Consumption', 'Recorded cash', 'Debt', 'Net worth / valuation'], r.history.map(h => [h.month, money(h.income), money(h.passiveIncome || '0'), money(h.expense), money(h.recordedCash),h.totalDebt==null?'N/A':money(h.totalDebt),h.recordedNetWorth==null?'N/A':money(h.recordedNetWorth)+' · '+h.totalStatus])); }
        if (r.fi && r.projection) {
          const projection = section('Crossover · simulation'); projection.append(el('p', 'Projected spending versus monthly withdrawal capacity. Actual passive income remains in recorded cash income above; it is never added to simulated withdrawals.', 'finance-caption'));
          chart(projection, 'Assumed monthly spending and withdrawal capacity', r.projection.points, [['projectedSpending', 'Projected spending'], ['withdrawalCapacity', 'Withdrawal capacity']]);
          projection.append(el('p', r.projection.requiredMonthlyContribution == null ? 'No remaining contribution periods can reach this target.' : 'Required end-of-month contribution: ' + money(r.projection.requiredMonthlyContribution), 'finance-caption'));
          const details = el('details'); details.append(el('summary', 'Projection values · VND')); const points = r.projection.points.filter((_, i, a) => i % 12 === 0 || i === a.length - 1); table(details, ['Date', 'Portfolio', 'Spending / month', 'Withdrawal / month'], points.map(p => [p.date, money(p.portfolio), money(p.projectedSpending), money(p.withdrawalCapacity)])); projection.append(details, button('Change scenario', editGoal));
        }
        if (r.alerts.length) { const alerts = section('Needs attention'); for (const a of r.alerts) alerts.append(el('p', a.message, 'finance-caption')); alerts.append(button('Open cash accounts', () => navigate('cashflow', 'accounts'))); }
      }
      status.textContent = 'Recorded assets snapshot · FI projections are assumptions.';
    }
    async function refresh() {
      if (disposed) return;
      if (dataTools?.hasDraft?.()) { await dataTools.refresh(); return; }
      if (ctx || wizard) { status.textContent = 'Finance changed. Your draft is kept; saving checks its revision.'; return; }
      const token = ++generation; status.textContent = 'Loading Finance…'; container.setAttribute('aria-busy', 'true');
      try { const r = await client.query('finance.overview'); if (disposed || token !== generation) return; state = r; const o = r.result.settings.onboarding; if (mode === 'overview' && o.status === 'new') { wizard = true; step = 0; draft = { ...o.draft }; } render(); }
      finally { if (!disposed && token === generation) container.setAttribute('aria-busy', 'false'); }
    }
    return { refresh, canLeave: () => !ctx?.busy && !ctx?.uncertain && dataTools?.canLeave?.() !== false, dispose() { disposed = true; generation++; dataTools?.dispose(); dialog.close(); dialog.remove(); container.classList.remove('finance-overview'); } };
  }
  const api = { percentToDecimal, decimalToPercent, formatPercent, goalPayload, mount };
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
  if (root) root.FinanceOverview = api;
})(typeof window === 'undefined' ? null : window);

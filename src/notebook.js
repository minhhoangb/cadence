(() => {
  'use strict';
  const N = window.Notebook;
  const content = document.getElementById('notebook-content');
  if (!N || !content) return;
  const pagesRoot = document.getElementById('notebook-pages');
  const search = document.getElementById('notebook-search');
  const status = document.getElementById('notebook-status');
  const dialog = document.getElementById('notebook-dialog');
  const form = document.getElementById('notebook-form');
  let storage;
  try { storage = localStorage; } catch { storage = { getItem() { throw Error('Storage unavailable'); } }; }
  const store = N.createStore(storage);
  let state = store.load();
  let submitDialog = null;
  let dialogOpener = null;
  let submitting = false;
  let dialogError = null;
  let requestId = 0;
  let retry = null;
  let selectedGoal = '';
  let editingPageId = '';
  let layoutController = null;
  const layoutDrafts = new Map();
  const checklistDrafts = new Map();
  const expandedGroups = new Set();
  let libraryGoalId = '';
  const currentPage = () => state?.pages.find(page => page.id === state.selection.pageId);
  function el(tag, className = '', text = '') {
    const node = document.createElement(tag);
    node.className = className;
    if (text) node.textContent = text;
    return node;
  }
  function announce(message, error = false) {
    status.replaceChildren(el('span', '', message));
    status.className = 'nb-status' + (error ? ' is-error' : '');
    if (retry) status.append(button('Try saving again', () => { const action = retry; if (action()) { if (dialog.open) dialog.close(); render(); } }, 'nb-text-button'));
  }
  function button(text, action, className = 'nb-secondary', label = '') {
    const node = el('button', className, text);
    node.type = 'button';
    if (label) { node.setAttribute('aria-label', label); node.title = label; }
    node.addEventListener('click', async event => {
      try { await action(event); } catch (error) { announce(error.message || String(error), true); }
    });
    return node;
  }
  function iconButton(icon, label, action, className = '') {
    const paths = {
      open: 'M14 3h7v7M21 3l-11 11M10 3H4a1 1 0 0 0-1 1v16a1 1 0 0 0 1 1h16a1 1 0 0 0 1-1v-6',
      edit: 'M16 3l5 5M3 21l5-1L21 7a2 2 0 0 0-5-5L3 15z',
      delete: 'M3 6h18M9 6V4h6v2M5 6l1 14h12l1-14M10 10v6M14 10v6',
    };
    const node = button('', action, 'nb-icon-button ' + className, label);
    node.innerHTML = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="' + paths[icon] + '"/></svg>';
    return node;
  }
  function commit(next, redraw = true) {
    if (layoutDrafts.size) next = { ...next, pages: next.pages.map(page => layoutDrafts.has(page.id) ? { ...page, layouts: { ...page.layouts, ...layoutDrafts.get(page.id) } } : page) };
    if (checklistDrafts.size) next = { ...next, pages: next.pages.map(page => ({ ...page, blocks: page.blocks.map(block => {
      const draft = checklistDrafts.get(block.id);
      return draft ? { ...draft, title: draft.title.trim(), items: filledTasks(draft.items) } : block;
    }) })) };
    if (!store.commit(next)) {
      retry = () => commit(next);
      announce(store.error, true);
      return false;
    }
    state = store.state;
    layoutDrafts.clear();
    retry = null;
    announce('Saved');
    if (redraw) {
      const focusId = document.activeElement?.id;
      render();
      if (focusId) document.getElementById(focusId)?.focus();
    }
    return true;
  }
  function update(pageId, updater, redraw = true) { return commit(N.updatePage(state, pageId, updater), redraw); }
  function selectPage(pageId) {
    if (commit({ ...state, selection: { ...state.selection, pageId } })) {
      selectedGoal = '';
      editingPageId = '';
      libraryGoalId = '';
      render();
      document.getElementById('nb-page-' + pageId)?.focus();
    }
  }
  function changeTab(tab) {
    commit({ ...state, selection: { ...state.selection, tab } });
  }
  function field(name, label, value = '', options = {}) {
    const wrapper = el('label', 'nb-field');
    wrapper.append(el('span', '', label));
    const input = el(options.choices ? 'select' : options.multiline ? 'textarea' : 'input');
    input.name = name;
    if (options.choices) for (const [key, text] of options.choices) {
      const option = el('option', '', text); option.value = key; input.append(option);
    }
    if (!options.multiline && !options.choices) input.type = options.type || 'text';
    input.value = value;
    input.required = Boolean(options.required);
    input.maxLength = options.maxLength || (options.multiline ? 20000 : 200);
    if (options.placeholder) input.placeholder = options.placeholder;
    input.setAttribute('aria-label', label);
    if (options.multiline) input.rows = options.rows || 4;
    wrapper.append(input);
    if (options.hint) wrapper.append(el('small', 'nb-muted', options.hint));
    return { wrapper, input };
  }
  function openDialog(title, fields, save, options = {}) {
    dialogOpener = document.activeElement;
    submitting = false;
    requestId++;
    form.replaceChildren();
    form.className = 'nb-dialog-form' + (options.kind ? ' nb-dialog-' + options.kind : '');
    const heading = el('h2', '', title); heading.id = 'notebook-dialog-title';
    const body = el('div', 'nb-dialog-body');
    if (options.description) body.append(el('p', 'nb-muted', options.description));
    for (const item of fields) body.append(item.wrapper || item);
    dialogError = el('p', 'nb-form-error'); dialogError.setAttribute('role', 'alert');
    const actions = el('div', 'nb-dialog-actions');
    actions.append(dialogError);
    actions.append(button('Cancel', () => dialog.close()));
    const saveButton = el('button', options.danger ? 'nb-danger' : 'nb-primary', options.saveLabel || 'Save'); saveButton.type = 'submit';
    actions.append(saveButton); form.append(heading, body, actions);
    submitDialog = save;
    dialog.showModal();
    (fields.find(item => item.input)?.input || saveButton).focus();
  }
  form.addEventListener('submit', async event => {
    event.preventDefault();
    if (submitting) return;
    const handler = submitDialog;
    submitting = true;
    const inputs = form.querySelectorAll('input, textarea, select');
    const saveButton = [...form.querySelectorAll('button')].find(node => node.type === 'submit');
    const saveLabel = saveButton?.textContent;
    inputs.forEach(input => { input.disabled = true; });
    if (saveButton) { saveButton.disabled = true; saveButton.textContent = 'Saving…'; }
    try {
      const result = await handler?.();
      if (handler !== submitDialog || !dialog.open) return;
      if (result !== false) { retry = null; dialog.close(); }
      else dialogError.textContent = store.error;
    } catch (error) { if (handler === submitDialog) dialogError.textContent = error.message || String(error); }
    finally {
      if (handler === submitDialog) {
        submitting = false;
        inputs.forEach(input => { input.disabled = false; });
        if (saveButton) { saveButton.disabled = false; saveButton.textContent = saveLabel; }
      }
    }
  });
  dialog.addEventListener('close', () => {
    requestId++; submitDialog = null; retry = null; submitting = false;
    if (store.error) announce(store.error, true);
    const opener = dialogOpener?.isConnected ? dialogOpener : document.getElementById(dialogOpener?.id || '');
    if (opener) opener.focus();
    else { content.tabIndex = -1; content.focus(); }
  });
  function confirmDelete(title, description, action) { openDialog(title, [], action, { description, danger: true, saveLabel: 'Delete' }); }
  function folderChoices() { return [['', 'No folder'], ...state.folders.map(folder => [folder.id, folder.name])]; }
  function editPage(page) {
    const title = field('title', 'Page title', page?.title || '', { required: true });
    const folder = field('folderId', 'Folder', (page || currentPage())?.folderId || '', { choices: folderChoices() });
    openDialog(page ? 'Page details' : 'New page', [title, folder], () => {
      if (page) return update(page.id, value => ({ ...value, title: title.input.value.trim(), folderId: folder.input.value }));
      const created = N.createPage(title.input.value, folder.input.value);
      return commit({ ...state, pages: [...state.pages, created], selection: { ...state.selection, pageId: created.id } });
    });
  }
  function editFolder(folder) {
    const name = field('name', 'Folder name', folder?.name || '', { required: true, maxLength: 100 });
    openDialog(folder ? 'Rename folder' : 'New folder', [name], () => {
      const value = name.input.value.trim();
      if (state.folders.some(item => item.id !== folder?.id && N.searchText(item.name) === N.searchText(value))) throw Error('This folder already exists.');
      return commit({ ...state, folders: folder ? state.folders.map(item => item.id === folder.id ? { ...item, name: value } : item) : [...state.folders, { id: N.id(), name: value }] });
    });
  }
  function renderPages() {
    pagesRoot.replaceChildren();
    if (!state) return;
    const needle = N.searchText(search.value);
    let found = 0;
    for (const folder of [...state.folders, { id: '', name: 'Unfiled pages' }]) {
      const pages = state.pages.filter(page => page.folderId === folder.id && N.searchText(page.title + ' ' + folder.name).includes(needle));
      if (!folder.id && !pages.length) continue;
      if (needle && !pages.length) continue;
      const group = el('section', 'nb-folder');
      const heading = el('div', 'nb-folder-heading');
      const collapsed = state.selection.collapsed.includes(folder.id);
      const toggle = button((collapsed && !needle ? '› ' : '⌄ ') + folder.name, () => {
        const keys = collapsed ? state.selection.collapsed.filter(key => key !== folder.id) : [...state.selection.collapsed, folder.id];
        commit({ ...state, selection: { ...state.selection, collapsed: keys } });
      }, 'nb-folder-toggle');
      toggle.id = 'nb-folder-' + (folder.id || 'root');
      toggle.setAttribute('aria-expanded', String(!collapsed || Boolean(needle)));
      heading.append(toggle);
      if (folder.id) heading.append(button('✎', () => editFolder(folder), 'nb-icon-button', 'Rename folder ' + folder.name), button('×', () => confirmDelete('Delete folder?', 'Pages will move out of this folder. Content, goals and links are preserved.', () => commit(N.removeFolder(state, folder.id))), 'nb-icon-button', 'Delete folder ' + folder.name));
      group.append(heading);
      for (const page of pages) {
        found++;
        if (collapsed && !needle) continue;
        const row = button(page.title, () => selectPage(page.id), 'nb-page' + (page.id === state.selection.pageId ? ' is-active' : ''));
        row.id = 'nb-page-' + page.id;
        row.title = page.title;
        if (page.id === state.selection.pageId) row.setAttribute('aria-current', 'page');
        const entry = el('div', 'nb-page-entry');
        const edit = iconButton('edit', 'Edit page details for ' + page.title, () => editPage(page), 'nb-page-edit');
        edit.id = 'nb-page-edit-' + page.id;
        entry.append(row, edit);
        group.append(entry);
      }
      pagesRoot.append(group);
    }
    if (!found) pagesRoot.append(el('p', 'nb-muted nb-sidebar-empty', needle ? 'No pages found. Try another search.' : 'Create your first page.'));
  }
  function empty(root, title, text, action, label) {
    const box = el('div', 'nb-empty'); box.append(el('h2', '', title), el('p', 'nb-muted', text));
    if (action) box.append(button(label, action, 'nb-primary'));
    root.append(box);
  }
  function render() {
    layoutController?.destroy(); layoutController = null;
    renderPages();
    content.replaceChildren();
    if (!state) {
      announce(store.error, true);
      empty(content, 'Could not open the notebook', 'Your data is preserved. Check storage permissions or a backup, then reopen the app.');
      return;
    }
    const page = currentPage();
    if (!page) { empty(content, 'A place for the long term', 'Create a page to write, set goals and organize resources.', () => editPage(), 'Create your first page'); return; }
    const header = el('header', 'nb-header');
    const titles = el('div');
    const titleRow = el('div', 'nb-page-title');
    const actions = el('div', 'nb-header-actions');
    const editing = editingPageId === page.id;
    if (editing) actions.append(button('Page details', () => editPage(page), 'nb-text-button'), button('×', () => confirmDelete('Delete page “' + page.title + '”?', 'All writing, goals and links on this page will be deleted.', () => commit({ ...state, pages: state.pages.filter(item => item.id !== page.id) })), 'nb-icon-button', 'Delete page'));
    const edit = button(editing ? 'Done' : 'Edit page', () => { editingPageId = editing ? '' : page.id; render(); document.getElementById('nb-edit-page')?.focus(); }, editing ? 'nb-primary' : 'nb-text-button');
    edit.id = 'nb-edit-page'; edit.setAttribute('aria-pressed', String(editing));
    titleRow.append(el('h1', '', page.title), edit);
    titles.append(el('p', 'nb-eyebrow', state.folders.find(folder => folder.id === page.folderId)?.name || 'NOTEBOOK'), titleRow);
    header.append(titles);
    if (editing) header.append(actions);
    content.append(header);
    const tabs = el('div', 'nb-tabs'); tabs.setAttribute('role', 'tablist'); tabs.setAttribute('aria-label', 'Page content');
    const labels = ['Writing', 'Long-term goals', 'Library'];
    const buttons = N.tabs.map((key, index) => {
      const tab = button(labels[index], () => changeTab(key), 'nb-tab' + (state.selection.tab === key ? ' is-active' : ''));
      tab.id = 'nb-tab-' + key; tab.setAttribute('role', 'tab'); tab.setAttribute('aria-selected', String(state.selection.tab === key)); tab.setAttribute('aria-controls', 'nb-tabpanel'); tab.tabIndex = state.selection.tab === key ? 0 : -1;
      tab.addEventListener('keydown', event => {
        let next;
        if (event.key === 'ArrowRight') next = (index + 1) % 3;
        if (event.key === 'ArrowLeft') next = (index + 2) % 3;
        if (event.key === 'Home') next = 0;
        if (event.key === 'End') next = 2;
        if (next !== undefined) { event.preventDefault(); if (commit({ ...state, selection: { ...state.selection, tab: N.tabs[next] } })) document.getElementById('nb-tab-' + N.tabs[next])?.focus(); }
      });
      return tab;
    });
    tabs.append(...buttons); content.append(tabs);
    const panel = el('div', 'nb-tabpanel'); panel.id = 'nb-tabpanel'; panel.setAttribute('role', 'tabpanel'); panel.setAttribute('aria-labelledby', 'nb-tab-' + state.selection.tab); content.append(panel);
    if (state.selection.tab === 'writing') renderWriting(panel, page);
    if (state.selection.tab === 'goals') renderGoals(panel, page);
    if (state.selection.tab === 'library') renderLibrary(panel, page);
  }
  function mountFrames(root, page, frames) {
    const focused = document.activeElement;
    const selection = focused && typeof focused.selectionStart === 'number' ? [focused.selectionStart, focused.selectionEnd] : null;
    layoutController?.destroy();
    root.replaceChildren();
    const livePage = state.pages.find(item => item.id === page.id);
    const tab = state.selection.tab;
    const saved = { ...livePage?.layouts?.[tab], ...layoutDrafts.get(page.id)?.[tab] };
    layoutController = window.NotebookLayout.mount(root, {
      frames, saved, editing: editingPageId === page.id,
      onSave(positions) {
        try { window.NotebookLayout.validateLayouts({ [tab]: positions }); }
        catch (error) { announce(error.message, true); return false; }
        layoutDrafts.set(page.id, { ...layoutDrafts.get(page.id), [tab]: positions });
        return commit(state, false);
      },
    });
    if (focused?.isConnected) { focused.focus(); if (selection) focused.setSelectionRange?.(...selection); }
  }
  const filledTasks = items => items.filter(item => item.text.trim()).map(item => ({ ...item, text: item.text.trim() }));
  function taskEditor(items, changed, addLabel = 'Add task') {
    const wrapper = el('div', 'nb-task-editor');
    const rows = el('div', 'nb-task-rows');
    const add = button('+ ' + addLabel, () => insert(items.length), 'nb-task-add', addLabel);
    wrapper.append(rows, add);
    function insert(index) {
      if (items.length >= 300) return;
      const item = { id: N.id(), text: '', done: false };
      items.splice(index, 0, item); changed(false); renderRows();
      document.getElementById('nb-task-' + item.id)?.focus();
    }
    function renderRows() {
      rows.replaceChildren(); add.disabled = items.length >= 300;
      for (const item of items) {
        const row = el('div', 'nb-task-row' + (item.done ? ' is-done' : ''));
        const check = el('input', 'nb-task-check'); check.type = 'checkbox'; check.checked = item.done;
        check.setAttribute('aria-label', item.text || 'Complete task');
        check.addEventListener('change', () => { item.done = check.checked; row.className = 'nb-task-row' + (item.done ? ' is-done' : ''); changed(true); });
        const text = el('textarea', 'nb-task-input'); text.rows = 1; text.value = item.text; text.maxLength = 2000;
        text.name = 'task-' + item.id; text.id = 'nb-task-' + item.id;
        text.placeholder = 'Task name…'; text.setAttribute('aria-label', 'Task name');
        text.addEventListener('input', () => { text.value = text.value.replace(/[\r\n]+/g, ' '); item.text = text.value; check.setAttribute('aria-label', text.value || 'Complete task'); changed(false); });
        text.addEventListener('change', () => changed(true));
        text.addEventListener('keydown', event => {
          if (event.isComposing || event.keyCode === 229) return;
          if (event.key === 'Enter') { event.preventDefault(); changed(true); insert(items.indexOf(item) + 1); }
          if (event.key === 'Escape' && !item.text.trim()) { event.preventDefault(); items.splice(items.indexOf(item), 1); changed(false); renderRows(); add.focus(); }
        });
        const remove = iconButton('delete', 'Delete task', () => { items.splice(items.indexOf(item), 1); changed(true); renderRows(); add.focus(); }, 'nb-task-delete');
        row.append(check, text, remove); rows.append(row);
      }
    }
    renderRows();
    return wrapper;
  }
  function viewHeading(eyebrow, title, description) {
    const node = el('div', 'nb-view-heading');
    node.append(el('p', 'nb-eyebrow', eyebrow), el('h2', '', title), el('p', 'nb-intro', description));
    return node;
  }
  function checklist(root, list, change, emptyText) {
    if (!list.length) root.append(el('p', 'nb-muted', emptyText));
    for (const item of list) {
      const label = el('label', 'nb-check-row' + (item.done ? ' is-done' : ''));
      const input = el('input'); input.type = 'checkbox'; input.checked = item.done; input.setAttribute('aria-label', item.text);
      input.id = 'nb-check-' + item.id;
      input.addEventListener('change', () => { if (!change(item.id, input.checked)) input.checked = item.done; });
      label.append(input, el('span', '', item.text)); root.append(label);
    }
  }
  function editBlock(page, type, block) {
    if (type === 'checklist') {
      const id = block?.id || N.id();
      if (!block && !update(page.id, p => ({ ...p, blocks: [...p.blocks, { id, type, title: '', text: '', items: [] }] }))) return;
      document.getElementById('nb-checklist-title-' + id)?.focus();
      return;
    }
    const title = field('title', 'Section title', block?.title || '', { placeholder: 'Notes to myself' });
    const value = field('text', 'Content', block?.text || '', { multiline: true, rows: 6, placeholder: 'Start writing…' });
    openDialog(block ? 'Edit content' : 'Add text', [title, value], () => {
      const edited = { id: block?.id || N.id(), type, title: title.input.value.trim(), text: value.input.value, items: [] };
      return update(page.id, p => ({ ...p, blocks: block ? p.blocks.map(item => item.id === block.id ? edited : item) : [...p.blocks, edited] }));
    }, { kind: 'writing' });
  }
  function renderWriting(root, page) {
    root.className = 'nb-tabpanel nb-writing';
    const intro = el('div', 'nb-writing-toolbar');
    intro.append(viewHeading('Writing', 'Space to think.', 'Ideas, reflections and small steps forward.'));
    const add = el('div', 'nb-writing-actions');
    add.append(button('+ Text', () => editBlock(page, 'text'), 'nb-secondary', 'Add text'), button('+ Checklist', () => editBlock(page, 'checklist'), 'nb-primary', 'Add checklist'));
    intro.append(add);
    const frames = [{ id: 'writing:intro', title: 'Introduction', node: intro }];
    page.blocks.forEach((block, index) => {
      const section = el('section', 'nb-block nb-paper'); section.dataset.blockId = block.id;
      const topline = el('div', 'nb-block-topline');
      topline.append(el('p', 'nb-eyebrow', block.type === 'checklist' ? 'Checklist' : 'Note'));
      section.append(topline);
      const header = el('div', 'nb-section-heading');
      if (block.type === 'checklist') {
        const draft = checklistDrafts.get(block.id) || structuredClone(block);
        const save = persist => {
          checklistDrafts.set(block.id, draft);
          if (persist) update(page.id, p => ({ ...p, blocks: p.blocks.map(item => item.id === block.id ? { ...draft, title: draft.title.trim(), items: filledTasks(draft.items) } : item) }), false);
        };
        const title = el('textarea', 'nb-checklist-title'); title.rows = 1; title.value = draft.title; title.maxLength = 200;
        title.id = 'nb-checklist-title-' + block.id; title.name = 'checklist-title-' + block.id;
        title.placeholder = 'Checklist name…'; title.setAttribute('aria-label', 'Checklist name');
        title.addEventListener('input', () => { title.value = title.value.replace(/[\r\n]+/g, ' '); draft.title = title.value; save(false); });
        title.addEventListener('change', () => save(true));
        title.addEventListener('keydown', event => {
          if (event.key === 'Enter' && !event.isComposing && event.keyCode !== 229) { event.preventDefault(); title.blur(); }
        });
        header.append(title);
        section.append(header, taskEditor(draft.items, save));
      } else header.append(el('h2', '', block.title || 'Untitled note'));
      const actions = el('div', 'nb-inline-actions');
      if (block.type === 'text') actions.append(button('Edit', () => editBlock(page, block.type, block), 'nb-text-button'));
      actions.append(iconButton('delete', 'Delete item ' + (block.title || 'content'), () => confirmDelete('Delete content block?', 'Only this block will be removed from the page.', () => update(page.id, p => ({ ...p, blocks: p.blocks.filter(item => item.id !== block.id) })))));
      topline.append(actions); if (block.type === 'text') section.append(header);
      if (block.type === 'text') section.append(el('p', 'nb-prose' + (block.text ? '' : ' nb-muted'), block.text || 'Nothing here yet. Choose Edit page to start writing.'));
      frames.push({ id: 'block:' + block.id, title: block.title || 'Content', node: section, w: .5, x: index % 2 ? .5 : 0, row: 'writing-' + Math.floor(index / 2) });
    });
    mountFrames(root, page, frames);
  }
  function editGoal(page, goal) {
    const title = field('title', 'Goal title', goal?.title || '', { required: true, placeholder: 'What do you want to achieve?' });
    const intent = field('intent', 'Why this matters', goal?.intent || '', { multiline: true, rows: 3, placeholder: 'What makes this goal worth pursuing?' });
    const due = field('dueDate', 'Due date (optional)', goal?.dueDate || '', { type: 'date' });
    intent.wrapper.className += ' nb-goal-intent';
    const milestoneItems = structuredClone(goal?.milestones || []);
    const stepItems = structuredClone(goal?.nextSteps || []);
    const milestones = el('section', 'nb-editor-section'); milestones.dataset.list = 'milestones';
    milestones.append(el('h3', '', 'Milestones'), taskEditor(milestoneItems, () => {}, 'Add milestone'));
    const steps = el('section', 'nb-editor-section'); steps.dataset.list = 'nextSteps';
    steps.append(el('h3', '', 'Next steps'), taskEditor(stepItems, () => {}, 'Add step'));
    openDialog(goal ? 'Edit goal' : 'New goal', [title, due, intent, milestones, steps], () => {
      const next = { id: goal?.id || N.id(), title: title.input.value.trim(), intent: intent.input.value, dueDate: due.input.value, completed: goal?.completed || false, milestones: filledTasks(milestoneItems), nextSteps: filledTasks(stepItems) };
      const success = update(page.id, p => ({ ...p, goals: goal ? p.goals.map(item => item.id === goal.id ? next : item) : [...p.goals, next] }));
      if (success) { selectedGoal = next.id; render(); }
      return success;
    }, { kind: 'goal' });
  }
  function renderGoals(root, page) {
    root.className = 'nb-tabpanel nb-goals';
    const toolbar = el('div', 'nb-toolbar');
    const intro = viewHeading('Long-term goals', 'A little closer, every day.', 'Turn a direction into milestones you can reach.');
    toolbar.append(intro);
    const choices = el('div', 'nb-goal-choices');
    const goal = page.goals.find(item => item.id === selectedGoal) || page.goals[0];
    for (const item of page.goals) {
      const choice = button((item.completed ? '✓ ' : '') + item.title, () => { selectedGoal = item.id; render(); document.getElementById('nb-goal-' + item.id)?.focus(); }, 'nb-goal-choice' + (item.id === goal?.id ? ' is-active' : ''));
      choice.id = 'nb-goal-' + item.id;
      choices.append(choice);
    }
    toolbar.append(button('+ Goal', () => editGoal(page), 'nb-primary', 'Add goal'));
    const frames = [{ id: 'goals:chooser', title: 'Goals', node: toolbar }];
    if (page.goals.length) frames.push({ id: 'goals:list', title: 'Choose a goal', node: choices });
    if (!goal) { const placeholder = el('div'); empty(placeholder, 'What do you want to work toward?', 'Set a long-term goal, break it into milestones and choose a next step.', () => editGoal(page), 'Create your first goal'); frames.push({ id: 'goals:empty', title: 'First goal', node: placeholder }); mountFrames(root, page, frames); return; }
    const summary = el('div', 'nb-goal-summary');
    summary.append(el('p', 'nb-eyebrow', goal.completed ? 'Completed' : 'In progress'));
    const head = el('div', 'nb-goal-header'); head.append(el('h2', '', goal.title));
    if (goal.dueDate) head.append(el('span', 'nb-tag', 'Due: ' + goal.dueDate.split('-').reverse().join('/')));
    summary.append(head, el('p', 'nb-prose' + (goal.intent ? '' : ' nb-muted'), goal.intent || 'Add your intention in Edit goal.'));
    const controls = el('div', 'nb-goal-actions');
    controls.append(el('span', 'nb-goal-state', goal.completed ? '✓ Goal completed' : 'In progress'), button(goal.completed ? 'Reopen goal' : 'Complete goal', () => update(page.id, p => ({ ...p, goals: p.goals.map(item => item.id === goal.id ? { ...item, completed: !item.completed } : item) })), 'nb-text-button'), button('Edit goal', () => editGoal(page, goal), 'nb-text-button'), button('Delete', () => confirmDelete('Delete goal?', 'Library links are preserved and detached from this goal.', () => update(page.id, p => N.removeGoal(p, goal.id))), 'nb-text-button nb-danger-text'));
    summary.append(controls);
    frames.push({ id: 'goal:' + goal.id + ':summary', title: 'Intention and due date', node: summary });
    const p = N.progress(goal);
    const progress = el('div', 'nb-progress');
    const caption = el('div', 'nb-progress-caption'); caption.append(el('span', '', p.total ? `${p.done} / ${p.total} milestones` : 'No milestones yet'), el('span', '', p.total ? p.percent + '%' : ''));
    const meter = el('progress'); meter.max = 100; meter.value = p.percent; meter.setAttribute('aria-label', 'Milestone progress');
    progress.append(caption, meter); frames.push({ id: 'goal:' + goal.id + ':progress', title: 'Progress', node: progress });
    for (const [key, title, emptyText] of [['milestones', 'Roadmap', 'Add milestones in Edit goal.'], ['nextSteps', 'Next steps', 'Choose a small action to get started.']]) {
      const box = el('section', 'nb-goal-box nb-paper'); box.append(el('p', 'nb-eyebrow', key === 'milestones' ? 'The bigger picture' : 'Keep moving'), el('h3', '', title));
      checklist(box, goal[key], (itemId, done) => update(page.id, pageValue => { const target = pageValue.goals.find(item => item.id === goal.id); target[key] = target[key].map(item => item.id === itemId ? { ...item, done } : item); return pageValue; }), emptyText);
      frames.push({ id: 'goal:' + goal.id + ':' + key, title, node: box, w: .5, x: key === 'milestones' ? 0 : .5, row: 'steps' });
    }
    const resources = el('div', 'nb-resource-link');
    resources.append(el('span', '', page.links.filter(link => link.goalId === goal.id).length + ' related resources'), button('Open in Library', () => {
      libraryGoalId = goal.id;
      for (const link of page.links.filter(link => link.goalId === goal.id)) expandedGroups.add(page.id + ':' + (link.groupId || ''));
      changeTab('library');
    }, 'nb-text-button'));
    frames.push({ id: 'goal:' + goal.id + ':resources', title: 'Related resources', node: resources });
    mountFrames(root, page, frames);
  }
  function editLink(page, link, groupId = '') {
    const url = field('url', 'URL', link?.url || '', { required: true, type: 'url', maxLength: 4096, placeholder: 'https://...' });
    const title = field('title', 'Title', link?.title || '', { maxLength: 300, placeholder: 'Leave blank to use the domain' });
    const group = field('groupId', 'Group', link?.groupId || groupId, { choices: [['', 'Ungrouped'], ...(page.linkGroups || []).map(item => [item.id, item.title])] });
    const goal = field('goalId', 'Goal', link?.goalId || libraryGoalId, { choices: [['', 'No goal'], ...page.goals.map(item => [item.id, item.title])] });
    const fetchStatus = el('p', 'nb-muted nb-fetch-status'); fetchStatus.setAttribute('role', 'status'); fetchStatus.setAttribute('aria-live', 'polite');
    const metadataInputs = { title: title.input };
    const dirty = new Set();
    for (const [key, input] of Object.entries(metadataInputs)) input.addEventListener('input', () => dirty.add(key));
    let sourceUrl = link?.url || '';
    let pendingFetch = null;
    let fetchTimer = null;
    let requestedUrl = '';
    function startFetch() {
      clearTimeout(fetchTimer); fetchTimer = null;
      let address;
      try { address = N.normalizeUrl(url.input.value); } catch (error) { fetchStatus.textContent = error.message; return; }
      if (requestedUrl === address && pendingFetch) return pendingFetch;
      requestedUrl = address;
      pendingFetch = fetchMetadata(address);
      return pendingFetch;
    }
    async function fetchMetadata(address) {
      const inputs = metadataInputs;
      if (address !== sourceUrl) for (const [key, input] of Object.entries(inputs)) if (!dirty.has(key)) input.value = '';
      sourceUrl = address;
      const invoke = window.__TAURI_INTERNALS__?.invoke;
      if (!invoke) { fetchStatus.textContent = 'Enter a title manually. Automatic titles are available in the desktop app.'; return; }
      const token = ++requestId;
      const before = Object.fromEntries(Object.entries(inputs).map(([key, input]) => [key, input.value]));
      fetchStatus.textContent = 'Fetching the title… You can keep typing; saving will wait for this request.';
      try {
        const metadata = await invoke('notebook_metadata', { url: address });
        if (token !== requestId || !dialog.open || N.normalizeUrl(url.input.value) !== address) return;
        for (const [key, input] of Object.entries(inputs)) {
          if (!before[key] && input.value === before[key] && typeof metadata[key] === 'string') {
            input.value = metadata[key];
          }
        }
        fetchStatus.textContent = 'Title fetched. You can edit it before saving.';
      } catch (error) {
        if (token === requestId && dialog.open) fetchStatus.textContent = String(error.message || error) + ' You can still enter a title and save manually.';
      }
    }
    url.input.addEventListener('input', event => {
      requestId++; clearTimeout(fetchTimer); fetchTimer = null; pendingFetch = null; requestedUrl = ''; fetchStatus.textContent = '';
      try { N.normalizeUrl(url.input.value); } catch { return; }
      if (event.inputType === 'insertFromPaste') return startFetch();
      fetchTimer = setTimeout(startFetch, 300);
    });
    url.input.addEventListener('change', startFetch);
    openDialog(link ? 'Edit link' : 'Save link', [url, fetchStatus, title, group, goal], async () => {
      const handler = submitDialog;
      if (fetchTimer !== null) startFetch();
      if (pendingFetch) await pendingFetch;
      if (!dialog.open || handler !== submitDialog) return false;
      const address = N.normalizeUrl(url.input.value);
      const duplicate = currentPage().links.find(item => item.url === address && item.id !== link?.id);
      if (duplicate) {
        libraryGoalId = '';
        expandedGroups.add(page.id + ':' + (duplicate.groupId || ''));
        if (!commit({ ...state, selection: { ...state.selection, tab: 'library' } })) return false;
        document.getElementById('nb-link-' + duplicate.id)?.scrollIntoView({ block: 'center' });
        announce('This link is already on this page. Showing the saved link.');
        return true;
      }
      const next = { ...link, id: link?.id || N.id(), url: address, title: title.input.value.trim() || new URL(address).hostname, description: link?.description || '', image: link?.image || '', note: link?.note || '', tags: link?.tags || [], goalId: goal.input.value, groupId: group.input.value };
      return update(page.id, p => N.saveLink(p, next));
    });
    dialog.addEventListener('close', () => clearTimeout(fetchTimer), { once: true });
  }
  async function openLink(url) {
    const address = N.normalizeUrl(url);
    if (window.__TAURI_INTERNALS__?.invoke) await window.__TAURI_INTERNALS__.invoke('notebook_open_url', { url: address });
    else window.open(address, '_blank', 'noopener,noreferrer');
  }
  function editLinkGroup(page, group) {
    const title = field('title', 'Title', group?.title || '', { required: true, placeholder: 'Upgrade myself' });
    openDialog(group ? 'Rename group' : 'New group', [title], () => {
      const name = title.input.value.trim();
      if ((page.linkGroups || []).some(item => item.id !== group?.id && N.searchText(item.title) === N.searchText(name))) throw Error('This group already exists.');
      const nextGroup = { id: group?.id || N.id(), title: name };
      if (group && expandedGroups.has(page.id + ':' + group.id)) expandedGroups.add(page.id + ':' + nextGroup.id);
      return update(page.id, p => ({
        ...p,
        linkGroups: group?.id ? p.linkGroups.map(item => item.id === group.id ? nextGroup : item) : [...(p.linkGroups || []), nextGroup],
        links: group && !group.id ? p.links.map(link => link.groupId ? link : { ...link, groupId: nextGroup.id }) : p.links,
      }));
    });
  }
  function renderLibrary(root, page) {
    root.className = 'nb-tabpanel nb-library';
    if (libraryGoalId && !page.goals.some(goal => goal.id === libraryGoalId)) libraryGoalId = '';
    const toolbar = el('div', 'nb-toolbar nb-library-toolbar');
    const actions = el('div', 'nb-library-actions');
    const addGroup = button('', () => editLinkGroup(page), 'nb-secondary', 'Add group');
    addGroup.innerHTML = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M20 10V7a2 2 0 0 0-2-2h-6l-2-2H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2h7M18 14v8M14 18h8"/></svg><span>Group</span>';
    const saveLink = button('', () => editLink(page), 'nb-primary', 'Save link');
    saveLink.innerHTML = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 5v14M5 12h14"/></svg><span>Save link</span>';
    actions.append(addGroup, saveLink);
    const heading = viewHeading('Library', 'Good things, kept together.', 'A personal collection to come back to.');
    const groupCount = (page.linkGroups || []).length + (page.links.some(link => !link.groupId) ? 1 : 0);
    heading.append(el('p', 'nb-collection-count', page.links.length + (page.links.length === 1 ? ' link' : ' links') + ' · ' + groupCount + (groupCount === 1 ? ' group' : ' groups')));
    toolbar.append(heading, actions);
    const frames = [{ id: 'library:toolbar', title: 'Save links', node: toolbar }];
    const groups = [...(page.linkGroups || []), { id: '', title: 'Ungrouped' }];
    for (const group of groups) {
      const links = page.links.filter(link => (link.groupId || '') === group.id);
      if (!links.length && !group.id) continue;
      const section = el('section', 'nb-link-group nb-paper');
      const header = el('div', 'nb-link-group-header');
      const key = page.id + ':' + group.id;
      const bodyId = 'nb-link-group-' + (group.id || 'ungrouped');
      const body = el('div', 'nb-link-group-body'); body.id = bodyId;
      body.hidden = !expandedGroups.has(key);
      const toggle = button('', () => { body.hidden = !body.hidden; toggle.setAttribute('aria-expanded', String(!body.hidden)); body.hidden ? expandedGroups.delete(key) : expandedGroups.add(key); }, 'nb-link-group-toggle', 'Toggle group ' + group.title);
      toggle.setAttribute('aria-expanded', String(!body.hidden)); toggle.setAttribute('aria-controls', bodyId);
      const folder = el('span', 'nb-group-folder'); folder.setAttribute('aria-hidden', 'true');
      folder.innerHTML = '<svg viewBox="0 0 24 24"><path d="M3 7V5a2 2 0 0 1 2-2h5l2 3h7a2 2 0 0 1 2 2v11a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7z"/></svg>';
      toggle.append(folder, el('span', 'nb-group-title', group.title), el('span', 'nb-group-count', String(links.length)), el('span', 'nb-group-chevron', '›'));
      header.append(toggle);
      const tools = el('div', 'nb-link-group-tools');
      tools.append(iconButton('edit', 'Rename group ' + group.title, () => editLinkGroup(page, group)));
      if (group.id) {
        tools.append(iconButton('delete', 'Delete group ' + group.title, () => confirmDelete('Delete group?', 'Links will move to Ungrouped.', () => update(page.id, p => N.removeLinkGroup(p, group.id))), 'nb-danger-text'));
      }
      header.append(tools);
      for (const link of links) {
        const row = el('article', 'nb-link-row'); row.id = 'nb-link-' + link.id;
        const caption = el('p', 'nb-link-caption', link.title);
        const actions = el('div', 'nb-link-row-actions');
        actions.append(iconButton('open', 'Open in Chrome', () => openLink(link.url)), iconButton('edit', 'Edit link', () => editLink(page, link)), iconButton('delete', 'Delete link', () => confirmDelete('Delete link?', 'Remove “' + link.title + '” from this page?', () => update(page.id, p => ({ ...p, links: p.links.filter(item => item.id !== link.id) }))), 'nb-danger-text'));
        row.append(caption, actions); body.append(row);
      }
      if (!links.length) body.append(el('p', 'nb-muted', 'No links in this group yet.'));
      body.append(button('+ Add link', () => editLink(page, null, group.id), 'nb-text-button', 'Add link to ' + group.title));
      section.append(header, body);
      frames.push({ id: 'link-group:' + (group.id || 'ungrouped'), title: group.title, node: section });
    }
    if (!page.links.length && !page.linkGroups?.length) {
      const placeholder = el('div');
      empty(placeholder, 'Your links, organized', 'Create a group, then add videos, articles and resources.', () => editLinkGroup(page), 'Create a group');
      frames.push({ id: 'library:empty', title: 'Library', node: placeholder });
    }
    mountFrames(root, page, frames);
  }
  search.addEventListener('input', renderPages);
  document.getElementById('notebook-add-page').addEventListener('click', () => { if (state) editPage(); });
  document.getElementById('notebook-add-folder').addEventListener('click', () => { if (state) editFolder(); });
  window.addEventListener('storage', event => {
    if (event.key === 'ocean_notebook') announce('The notebook changed in another window. Reopen the app before editing to avoid overwriting changes.', true);
  });
  render();
})();

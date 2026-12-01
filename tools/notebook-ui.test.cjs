const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const N = require('../src/notebook-model.js');
const L = require('../src/notebook-layout.js');

// Minimal DOM boundary; the complete UI script and model execute unchanged.
class Element {
  constructor(tag = 'div') { this.tagName = tag.toUpperCase(); this.children = []; this.listeners = {}; this.attributes = {}; this.value = ''; this.dataset = {}; this.style = {}; this.className = ''; this.textContent = ''; this.open = false; }
  append(...nodes) { for (const node of nodes) { if (typeof node === 'string') continue; node.remove(); this.children.push(node); node.parentElement = this; } }
  remove() { if (this.parentElement) this.parentElement.children = this.parentElement.children.filter(node => node !== this); this.parentElement = null; }
  replaceChildren(...nodes) { this.children.forEach(node => { node.parentElement = null; }); this.children = []; this.append(...nodes); }
  get clientWidth() { return 700; }
  get scrollHeight() { return 100; }
  getBoundingClientRect() { return { left: 0, top: 0, width: 700, height: 100 }; }
  setAttribute(name, value) { this.attributes[name] = String(value); }
  getAttribute(name) { return this.attributes[name] ?? null; }
  addEventListener(name, handler) { (this.listeners[name] ||= []).push(handler); }
  async emit(name, event = {}) { for (const fn of this.listeners[name] || []) await fn({ target: this, preventDefault() {}, ...event }); }
  focus() { this.focused = true; if (this.ownerDocument) this.ownerDocument.activeElement = this; }
  showModal() { this.open = true; }
  close() { this.open = false; for (const fn of this.listeners.close || []) fn({ target: this }); }
  querySelectorAll(selector) { return walk(this).filter(node => selector === 'button' ? node.tagName === 'BUTTON' : selector === 'input, textarea, select' ? ['INPUT', 'TEXTAREA', 'SELECT'].includes(node.tagName) : false); }
  scrollIntoView() {}
}
function walk(root) { return root.children.flatMap(child => [child, ...walk(child)]); }
function setup() {
  const nodes = Object.fromEntries(['notebook-pages', 'notebook-content', 'notebook-status', 'notebook-search', 'notebook-add-page', 'notebook-add-folder', 'notebook-dialog', 'notebook-form'].map(id => [id, new Element(id === 'notebook-form' ? 'form' : 'div')]));
  let raw = null; let fail = false; const metadataRequests = []; const opened = [];
  const localStorage = { getItem: () => raw, setItem(key, value) { if (fail) throw Error('quota'); raw = value; } };
  const window = { Notebook: N, NotebookLayout: L, __TAURI_INTERNALS__: { invoke(command, args) { if (command === 'notebook_open_url') { opened.push(args.url); return Promise.resolve(); } assert.equal(command, 'notebook_metadata'); return new Promise((resolve, reject) => { metadataRequests.push({ url: args.url, resolve, reject }); }); } }, addEventListener() {}, removeEventListener() {} };
  const document = { getElementById: id => nodes[id] || Object.values(nodes).flatMap(walk).find(node => node.id === id), createElement(tag) { const node = new Element(tag); node.ownerDocument = document; return node; }, activeElement: null, addEventListener() {}, removeEventListener() {}, defaultView: window };
  Object.values(nodes).forEach(node => { node.ownerDocument = document; });
  const context = vm.createContext({ window, document, localStorage, URL, structuredClone, crypto: globalThis.crypto, setTimeout, clearTimeout, console });
  vm.runInContext(fs.readFileSync(require('node:path').join(__dirname, '../src/notebook.js'), 'utf8'), context);
  return { nodes, window, opened, metadataRequests, get data() { return JSON.parse(raw); }, set fail(value) { fail = value; }, resolve(value, index = metadataRequests.length - 1) { metadataRequests[index].resolve(value); } };
}
function button(root, label) { const item = walk(root).find(node => node.tagName === 'BUTTON' && (node.textContent === label || node.attributes['aria-label'] === label)); assert(item, `Missing button: ${label}`); return item; }
function input(root, name) { const item = walk(root).find(node => node.name === name); assert(item, `Missing field: ${name}`); return item; }

(async () => {
  const app = setup();
  const { nodes } = app;
  const pageEditing = setup();
  const pageNodes = pageEditing.nodes;
  const editPage = button(pageNodes['notebook-pages'], 'Edit page details for My 2027 self');
  assert.equal(editPage.parentElement, button(pageNodes['notebook-pages'], 'My 2027 self').parentElement);
  await editPage.emit('click');
  input(pageNodes['notebook-form'], 'title').value = 'My 2027 plans';
  await pageNodes['notebook-form'].emit('submit');
  assert.equal(pageEditing.data.pages[0].title, 'My 2027 plans');
  await button(nodes['notebook-content'], 'Library').emit('click');
  assert.equal(walk(nodes['notebook-content']).some(node => ['libraryQuery', 'libraryGoal'].includes(node.name)), false, 'Library has no search or goal filter controls');
  await button(nodes['notebook-content'], 'Add group').emit('click');
  input(nodes['notebook-form'], 'title').value = 'Upgrade myself';
  await nodes['notebook-form'].emit('submit');
  const groupId = app.data.pages[0].linkGroups[0].id;
  await button(nodes['notebook-content'], 'Save link').emit('click');
  assert.equal(walk(nodes['notebook-form']).some(node => node.tagName === 'BUTTON' && node.textContent === 'Fetch title'), false, 'Titles are fetched automatically without a fetch button');
  assert.deepEqual(walk(nodes['notebook-form']).filter(node => node.name).map(node => node.name), ['url', 'title', 'groupId', 'goalId']);
  input(nodes['notebook-form'], 'url').value = 'https://youtube.com/watch?v=growth';
  input(nodes['notebook-form'], 'title').value = 'Build better habits';
  input(nodes['notebook-form'], 'groupId').value = groupId;
  await nodes['notebook-form'].emit('submit');
  const groupToggle = button(nodes['notebook-content'], 'Toggle group Upgrade myself');
  assert.equal(groupToggle.attributes['aria-expanded'], 'false');
  const groupBody = walk(nodes['notebook-content']).find(node => node.id === groupToggle.attributes['aria-controls']);
  assert.equal(groupBody.hidden, true);
  await groupToggle.emit('click');
  assert.equal(groupBody.hidden, false);
  assert.equal(walk(groupBody).some(node => node.tagName === 'IMG'), false);
  await button(groupBody, 'Open in Chrome').emit('click');
  assert.equal(app.opened[0], 'https://youtube.com/watch?v=growth');
  for (const label of ['Open in Chrome', 'Edit link', 'Delete link']) {
    assert.equal(button(groupBody, label).textContent, '', 'Link actions must use small icons, with accessible labels');
  }
  await button(groupBody, 'Delete link').emit('click');
  await nodes['notebook-form'].emit('submit');
  assert.equal(app.data.pages[0].links.length, 0);
  await button(nodes['notebook-content'], 'Writing').emit('click');
  assert.equal(button(nodes['notebook-content'], 'Edit page').parentElement, walk(nodes['notebook-content']).find(node => node.tagName === 'H1').parentElement);
  await button(nodes['notebook-content'], 'Edit page').emit('click');
  assert.equal(nodes['notebook-dialog'].open, false, 'Edit page must toggle layout editing rather than open the page-name dialog');
  assert.equal(button(nodes['notebook-content'], 'Done').attributes['aria-pressed'], 'true');
  assert(walk(nodes['notebook-content']).some(node => node.className === 'nb-frame-drag' && !node.hidden));
  await button(nodes['notebook-content'], 'Done').emit('click');
  assert(walk(nodes['notebook-content']).filter(node => node.className === 'nb-frame-drag').every(node => node.hidden));
  await button(nodes['notebook-content'], 'Library').emit('click');
  assert.equal(app.data.selection.tab, 'library');
  await button(nodes['notebook-content'], 'Save link').emit('click');
  input(nodes['notebook-form'], 'url').value = 'https://example.com';
  const metadataTask = input(nodes['notebook-form'], 'url').emit('input', { inputType: 'insertFromPaste' });
  assert.equal(app.metadataRequests.length, 1, 'Pasting starts metadata immediately, without blur');
  const blurTask = input(nodes['notebook-form'], 'url').emit('change');
  assert.equal(app.metadataRequests.length, 1, 'Blur must not duplicate a paste request');
  input(nodes['notebook-form'], 'title').value = 'Tên tự nhập';
  app.resolve({ title: 'Tên trên mạng', description: 'Tài liệu Rust', image: '' });
  await metadataTask; await blurTask;
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(input(nodes['notebook-form'], 'title').value, 'Tên tự nhập', 'Metadata must not overwrite a manual edit');
  await nodes['notebook-form'].emit('submit');
  assert.equal(app.data.pages[0].links[0].title, 'Tên tự nhập');
  assert.equal(app.data.pages[0].links[0].description, '', 'Removed description is not populated from metadata');
  await button(nodes['notebook-content'], 'Save link').emit('click');
  input(nodes['notebook-form'], 'url').value = 'https://another.example.com';
  input(nodes['notebook-form'], 'title').value = 'Bản nháp chưa lưu';
  app.fail = true;
  await nodes['notebook-form'].emit('submit');
  assert.equal(nodes['notebook-dialog'].open, true);
  assert.equal(input(nodes['notebook-form'], 'title').value, 'Bản nháp chưa lưu');
  assert.equal(app.data.pages[0].links.length, 1);
  app.fail = false;
  await nodes['notebook-form'].emit('submit');
  assert.equal(app.data.pages[0].links.length, 2);
  assert.equal(nodes['notebook-dialog'].open, false);
  await button(nodes['notebook-content'], 'Rename group Ungrouped').emit('click');
  input(nodes['notebook-form'], 'title').value = 'Learning resources';
  app.fail = true;
  await nodes['notebook-form'].emit('submit');
  assert.equal(nodes['notebook-dialog'].open, true);
  assert(app.data.pages[0].links.every(link => link.groupId === ''));
  app.fail = false;
  await nodes['notebook-form'].emit('submit');
  const renamedGroup = app.data.pages[0].linkGroups.find(group => group.title === 'Learning resources');
  assert(renamedGroup, 'Renaming Ungrouped creates a named group');
  assert(app.data.pages[0].links.every(link => link.groupId === renamedGroup.id), 'All ungrouped links stay together after rename');
  assert.equal(app.data.pages[0].links.length, 2);
  await button(nodes['notebook-content'], 'Rename group Learning resources').emit('click');
  input(nodes['notebook-form'], 'title').value = 'My resources';
  await nodes['notebook-form'].emit('submit');
  assert.equal(app.data.pages[0].linkGroups.find(group => group.id === renamedGroup.id).title, 'My resources');
  await button(nodes['notebook-content'], 'Writing').emit('click');
  async function addInlineChecklist(title, tasks) {
    await button(nodes['notebook-content'], 'Add checklist').emit('click');
    assert.equal(nodes['notebook-dialog'].open, false, 'Checklist opens directly on the page, without a textarea dialog');
    const block = app.data.pages[0].blocks.at(-1);
    const section = walk(nodes['notebook-content']).find(node => node.dataset.blockId === block.id);
    const name = input(section, 'checklist-title-' + block.id);
    name.value = title; await name.emit('input'); await name.emit('change');
    for (const text of tasks) {
      await button(section, 'Add task').emit('click');
      const task = walk(section).filter(node => node.className === 'nb-task-input').at(-1);
      task.value = text; await task.emit('input'); await task.emit('change');
    }
    return { block, section };
  }
  const inline = await addInlineChecklist('Việc của tôi', ['Đọc sách', 'Tập thể dục']);
  assert.equal(app.data.pages[0].blocks.at(-1).title, 'Việc của tôi');
  const checkbox = walk(nodes['notebook-content']).find(node => node.type === 'checkbox' && node.attributes['aria-label'] === 'Đọc sách');
  assert(checkbox); checkbox.checked = true; await checkbox.emit('change');
  assert.equal(app.data.pages[0].blocks.at(-1).items[0].done, true);
  const savedTask = app.data.pages[0].blocks.at(-1).items[0];
  const taskInput = input(inline.section, 'task-' + savedTask.id);
  app.fail = true; taskInput.value = 'Đọc sách mỗi ngày'; await taskInput.emit('input'); await taskInput.emit('change');
  assert.equal(app.data.pages[0].blocks.at(-1).items[0].text, 'Đọc sách');
  assert.equal(taskInput.value, 'Đọc sách mỗi ngày', 'Failed inline saves retain the visible draft');
  app.fail = false; await button(nodes['notebook-status'], 'Try saving again').emit('click');
  assert.equal(app.data.pages[0].blocks.at(-1).items[0].text, 'Đọc sách mỗi ngày');
  assert.equal(app.data.pages[0].blocks.at(-1).items[0].id, savedTask.id);
  const repeated = await addInlineChecklist('Các lần luyện tập', ['Luyện tập', 'Luyện tập']);
  const repeatedItems = app.data.pages[0].blocks.at(-1).items;
  assert.notEqual(repeatedItems[0].id, repeatedItems[1].id, 'Repeated task names retain independent IDs');
  const lastInput = input(repeated.section, 'task-' + repeatedItems[1].id);
  await lastInput.emit('keydown', { key: 'Enter', isComposing: true });
  assert.equal(walk(repeated.section).filter(node => node.className === 'nb-task-input').length, 2, 'IME Enter must not add a task');
  await lastInput.emit('keydown', { key: 'Enter' });
  assert.equal(walk(repeated.section).filter(node => node.className === 'nb-task-input').length, 3);
  assert.equal(app.data.pages[0].blocks.at(-1).items.length, 2, 'Blank task drafts are not persisted');
  const failedTask = input(repeated.section, 'task-' + repeatedItems[0].id);
  app.fail = true; failedTask.value = 'Luyện tập hằng ngày'; await failedTask.emit('input'); await failedTask.emit('change');
  app.fail = false; await button(nodes['notebook-content'], 'Library').emit('click');
  assert.equal(app.data.pages[0].blocks.at(-1).items[0].text, 'Luyện tập hằng ngày', 'A later successful navigation save must include failed checklist drafts');
  await button(nodes['notebook-content'], 'Writing').emit('click');
  await nodes['notebook-add-page'].emit('click');
  input(nodes['notebook-form'], 'title').value = 'Học Rust';
  await nodes['notebook-form'].emit('submit');
  assert.equal(app.data.pages[1].title, 'Học Rust');
  assert.equal(app.data.pages[1].links.length, 0);
  await button(nodes['notebook-pages'], 'My 2027 self').emit('click');
  assert.equal(app.data.selection.pageId, app.data.pages[0].id);
  await button(nodes['notebook-content'], 'Long-term goals').emit('click');
  await button(nodes['notebook-content'], 'Add goal').emit('click');
  input(nodes['notebook-form'], 'title').value = 'Đọc 12 cuốn sách';
  const milestones = walk(nodes['notebook-form']).find(node => node.dataset.list === 'milestones');
  for (const text of ['Chọn sách', 'Đọc cuốn đầu tiên']) {
    await button(milestones, 'Add milestone').emit('click');
    const item = walk(milestones).filter(node => node.className === 'nb-task-input').at(-1);
    item.value = text; await item.emit('input');
  }
  const milestoneCheck = walk(milestones).find(node => node.type === 'checkbox');
  milestoneCheck.checked = true; await milestoneCheck.emit('change');
  await nodes['notebook-form'].emit('submit');
  assert.equal(N.progress(app.data.pages[0].goals[0]).percent, 50);
  await button(nodes['notebook-content'], 'Open in Library').emit('click');
  assert.equal(app.data.selection.tab, 'library');
  assert.equal(walk(nodes['notebook-content']).filter(node => node.className === 'nb-link-row').length, app.data.pages[0].links.length, 'Opening from a goal must not leave invisible filters');
  await button(nodes['notebook-content'], 'Save link').emit('click');
  input(nodes['notebook-form'], 'url').value = 'https://pending.example.com';
  const pendingTask = input(nodes['notebook-form'], 'url').emit('input', { inputType: 'insertFromPaste' });
  const pendingSave = nodes['notebook-form'].emit('submit');
  assert.equal(nodes['notebook-dialog'].open, true, 'Saving should wait for pending metadata');
  app.resolve({ title: 'Thông tin trả về', description: 'Mô tả đúng nguồn', image: 'https://pending.example.com/cover.png' });
  await pendingTask; await pendingSave;
  assert.equal(app.data.pages[0].links[0].title, 'Thông tin trả về');
  const cardTitle = walk(nodes['notebook-content']).find(node => node.className === 'nb-link-caption' && node.textContent === 'Thông tin trả về');
  await button(cardTitle.parentElement, 'Edit link').emit('click');
  input(nodes['notebook-form'], 'url').value = 'https://replacement.example.com';
  const replacementTask = input(nodes['notebook-form'], 'url').emit('change');
  app.resolve({ title: 'Nguồn mới', description: 'Mô tả mới', image: 'https://replacement.example.com/new.png' });
  await replacementTask;
  await nodes['notebook-form'].emit('submit');
  const replaced = app.data.pages[0].links.find(link => link.url === 'https://replacement.example.com/');
  assert.equal(replaced.title, 'Nguồn mới');
  assert.equal(replaced.image, '', 'Images are not imported or rendered');
  await button(nodes['notebook-content'], 'Save link').emit('click');
  input(nodes['notebook-form'], 'url').value = 'https://cancelled.example.com';
  const cancelFetch = input(nodes['notebook-form'], 'url').emit('change');
  const cancelSave = nodes['notebook-form'].emit('submit');
  nodes['notebook-dialog'].close();
  app.resolve({ title: 'Không được lưu', description: '', image: '' });
  await cancelFetch; await cancelSave;
  assert.equal(app.data.pages[0].links.some(link => link.url.includes('cancelled')), false);

  const auto = setup();
  const autoForm = auto.nodes['notebook-form'];
  await button(auto.nodes['notebook-content'], 'Library').emit('click');
  await button(auto.nodes['notebook-content'], 'Save link').emit('click');
  input(autoForm, 'url').value = 'https://typed.example.com';
  await input(autoForm, 'url').emit('input', { inputType: 'insertText' });
  assert.equal(auto.metadataRequests.length, 0, 'Typing is debounced');
  const typedSave = autoForm.emit('submit');
  assert.equal(auto.metadataRequests.length, 1, 'Save flushes the pending automatic fetch');
  auto.resolve({ title: 'Typed link title' });
  await typedSave;
  assert.equal(auto.data.pages[0].links[0].title, 'Typed link title');
  await button(auto.nodes['notebook-content'], 'Save link').emit('click');
  input(autoForm, 'url').value = 'https://first.example.com';
  const firstPaste = input(autoForm, 'url').emit('input', { inputType: 'insertFromPaste' });
  input(autoForm, 'url').value = 'https://second.example.com';
  const secondPaste = input(autoForm, 'url').emit('input', { inputType: 'insertFromPaste' });
  auto.resolve({ title: 'Stale first title' }, 1);
  await firstPaste;
  assert.equal(input(autoForm, 'title').value, '', 'An older paste response cannot fill the replacement URL');
  auto.resolve({ title: 'Latest title' }, 2);
  await secondPaste;
  assert.equal(input(autoForm, 'title').value, 'Latest title');
  auto.nodes['notebook-dialog'].close();
  await button(auto.nodes['notebook-content'], 'Save link').emit('click');
  input(autoForm, 'url').value = 'https://cancelled-timer.example.com';
  await input(autoForm, 'url').emit('input', { inputType: 'insertText' });
  auto.nodes['notebook-dialog'].close();
  await button(auto.nodes['notebook-content'], 'Save link').emit('click');
  await new Promise(resolve => setTimeout(resolve, 350));
  assert.equal(auto.metadataRequests.length, 3, 'Closing a dialog cancels its scheduled fetch, even if another dialog opens');
  input(autoForm, 'url').value = 'https://offline.example.com';
  const failedPaste = input(autoForm, 'url').emit('input', { inputType: 'insertFromPaste' });
  auto.metadataRequests[3].reject(Error('Offline'));
  await failedPaste;
  input(autoForm, 'title').value = 'My manual title';
  await autoForm.emit('submit');
  assert.equal(auto.data.pages[0].links[0].title, 'My manual title', 'Metadata failure still allows manual save');
  console.log('Notebook UI passed: tabs/pages, metadata race, retained draft on failed save, retry, checklists, goals and related library.');
})().catch(error => { console.error(error); process.exitCode = 1; });

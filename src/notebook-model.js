((root) => {
  'use strict';
  const Layout = typeof module !== 'undefined' && module.exports ? require('./notebook-layout.js') : root.NotebookLayout;
  const tabs = ['writing', 'goals', 'library'];
  const id = () => crypto.randomUUID();
  const searchText = value => String(value).normalize('NFD').replace(/\p{M}/gu, '').replace(/[đĐ]/g, 'd').toLocaleLowerCase('en').trim();
  function invalid() { throw new Error('Invalid notebook data.'); }
  function str(value, max = 200, required = false) {
    if (typeof value !== 'string' || value.length > max || (required && !value.trim())) invalid();
    return value;
  }
  function rows(value, max, map) {
    if (!Array.isArray(value) || value.length > max) invalid();
    const ids = new Set();
    return value.map(row => {
      if (!row || typeof row !== 'object') invalid();
      const key = str(row.id, 100, true);
      if (ids.has(key)) invalid();
      ids.add(key);
      return { id: key, ...map(row) };
    });
  }
  function bool(value) { if (typeof value !== 'boolean') invalid(); return value; }
  function date(value) {
    str(value, 10);
    if (value && (!/^\d{4}-\d{2}-\d{2}$/.test(value) || !Number.isFinite(Date.parse(value)) || new Date(value).toISOString().slice(0, 10) !== value)) invalid();
    return value;
  }
  function normalizeUrl(value) {
    if (typeof value !== 'string' || value.length > 4096) throw new Error('The URL is too long or invalid.');
    let url;
    try { url = new URL(value.trim()); } catch { throw new Error('Enter a full URL starting with https:// or http://.'); }
    if (!['https:', 'http:'].includes(url.protocol) || !url.hostname || url.username || url.password) throw new Error('Only HTTP(S) URLs without credentials are supported.');
    return url.href;
  }
  function items(value) { return rows(value, 300, row => ({ text: str(row.text, 2000, true), done: bool(row.done) })); }
  function validatePage(page, folderIds) {
    if (!page || !folderIds.has(page.folderId)) invalid();
    const goals = rows(page.goals, 100, goal => ({ title: str(goal.title, 200, true), intent: str(goal.intent, 20000), dueDate: date(goal.dueDate), completed: bool(goal.completed), milestones: items(goal.milestones), nextSteps: items(goal.nextSteps) }));
    const goalIds = new Set(['', ...goals.map(goal => goal.id)]);
    const linkGroups = rows(page.linkGroups === undefined ? [] : page.linkGroups, 100, group => ({ title: str(group.title, 200, true) }));
    const groupIds = new Set(['', ...linkGroups.map(group => group.id)]);
    const urls = new Set();
    const links = rows(page.links, 1000, link => {
      const url = normalizeUrl(link.url);
      if (urls.has(url) || !goalIds.has(link.goalId) || !groupIds.has(link.groupId === undefined ? '' : link.groupId) || !Array.isArray(link.tags) || link.tags.length > 20) invalid();
      urls.add(url);
      return { url, title: str(link.title, 300, true), description: str(link.description, 5000), image: link.image ? normalizeUrl(link.image) : '', note: str(link.note, 5000), tags: [...new Set(link.tags.map(tag => str(tag, 60, true).trim()))], goalId: link.goalId, groupId: link.groupId || '' };
    });
    return { folderId: page.folderId, title: str(page.title, 200, true), layouts: Layout.validateLayouts(page.layouts), blocks: rows(page.blocks, 200, block => {
      if (!['text', 'checklist'].includes(block.type)) invalid();
      return { type: block.type, title: str(block.title, 200), text: str(block.text, 20000), items: items(block.items) };
    }), goals, links, linkGroups };
  }
  function validateBoard(value) {
    if (!value || value.version !== 1) invalid();
    const folders = rows(value.folders, 100, folder => ({ name: str(folder.name, 100, true) }));
    const folderIds = new Set(['', ...folders.map(folder => folder.id)]);
    const pages = rows(value.pages, 300, page => validatePage(page, folderIds));
    const selection = value.selection;
    if (!selection || !tabs.includes(selection.tab) || !Array.isArray(selection.collapsed) || selection.collapsed.some(key => !folderIds.has(key))) invalid();
    return { version: 1, folders, pages, selection: { pageId: pages.some(page => page.id === selection.pageId) ? selection.pageId : pages[0]?.id || '', tab: selection.tab, collapsed: [...new Set(selection.collapsed)] } };
  }
  function createPage(title, folderId = '') {
    return { id: id(), folderId, title: str(title.trim(), 200, true), blocks: [], goals: [], links: [], linkGroups: [] };
  }
  function createBoard() {
    const folder = { id: id(), name: 'Personal' };
    const page = createPage('My 2027 self', folder.id);
    page.blocks = [
      { id: id(), type: 'checklist', title: 'What I want to achieve', text: '', items: [] },
      { id: id(), type: 'text', title: 'Why this matters', text: '', items: [] },
      { id: id(), type: 'text', title: 'Notes to myself', text: '', items: [] },
    ];
    return { version: 1, folders: [folder], pages: [page], selection: { pageId: page.id, tab: 'writing', collapsed: [] } };
  }
  function updatePage(board, pageId, updater) {
    if (!board.pages.some(page => page.id === pageId)) throw new Error('Page not found.');
    return validateBoard({ ...board, pages: board.pages.map(page => page.id === pageId ? updater(structuredClone(page)) : page) });
  }
  function removeFolder(board, folderId) {
    return validateBoard({ ...board, folders: board.folders.filter(folder => folder.id !== folderId), pages: board.pages.map(page => page.folderId === folderId ? { ...page, folderId: '' } : page), selection: { ...board.selection, collapsed: board.selection.collapsed.filter(key => key !== folderId) } });
  }
  function removeGoal(page, goalId) {
    return { ...page, goals: page.goals.filter(goal => goal.id !== goalId), links: page.links.map(link => link.goalId === goalId ? { ...link, goalId: '' } : link) };
  }
  function removeLinkGroup(page, groupId) {
    return { ...page, linkGroups: page.linkGroups.filter(group => group.id !== groupId), links: page.links.map(link => link.groupId === groupId ? { ...link, groupId: '' } : link) };
  }
  function progress(goal) {
    const total = goal.milestones.length;
    const done = goal.milestones.filter(item => item.done).length;
    return { done, total, percent: total ? Math.round(done * 100 / total) : 0 };
  }
  function matchingLinks(page, query = '', tag = '', goalId = '') {
    const needle = searchText(query);
    return page.links.filter(link => (!tag || link.tags.includes(tag)) && (!goalId || link.goalId === goalId) && searchText([link.title, link.description, link.note, link.url, ...link.tags].join(' ')).includes(needle));
  }
  function saveLink(page, link) {
    const normalized = { ...link, url: normalizeUrl(link.url) };
    const existing = page.links.find(item => item.id !== link.id && item.url === normalized.url);
    if (existing) return page;
    return { ...page, links: page.links.some(item => item.id === link.id) ? page.links.map(item => item.id === link.id ? normalized : item) : [normalized, ...page.links] };
  }
  function createStore(storage) {
    let state = null;
    let blocked = false;
    let error = '';
    let previousRaw;
    return {
      get state() { return state; },
      get blocked() { return blocked; },
      get error() { return error; },
      load() {
        try {
          const raw = storage.getItem('ocean_notebook');
          state = raw === null ? createBoard() : validateBoard(JSON.parse(raw));
          previousRaw = raw;
          error = '';
          return state;
        } catch {
          blocked = true;
          error = 'Could not load the notebook. Your data is preserved; check storage permissions or a backup before reloading.';
          return null;
        }
      },
      commit(next) {
        if (blocked) return false;
        try {
          if (storage.getItem('ocean_notebook') !== previousRaw) {
            blocked = true;
            error = 'The notebook changed in another window. Your draft is preserved; reopen the app before continuing to avoid overwriting changes.';
            return false;
          }
          const checked = validateBoard(next);
          const serialized = JSON.stringify(checked);
          storage.setItem('ocean_notebook', serialized);
          previousRaw = serialized;
          state = checked;
          error = '';
          return true;
        } catch (cause) {
          error = 'Could not save the notebook. Keep your draft and try again. ' + cause.message;
          return false;
        }
      },
    };
  }
  const api = { id, tabs, searchText, createBoard, createPage, validateBoard, updatePage, removeFolder, removeGoal, removeLinkGroup, progress, normalizeUrl, matchingLinks, saveLink, createStore };
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
  else root.Notebook = api;
})(typeof window === 'undefined' ? globalThis : window);

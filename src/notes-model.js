((root) => {
  'use strict';
  const GROUPS = [
    { id: 'ideas', name: 'Ideas' }, { id: 'personal', name: 'Personal' },
    { id: 'work', name: 'Work' }, { id: 'meetings', name: 'Meeting notes' },
  ];
  const emptyBoard = () => ({ version: 1, groups: GROUPS.map((group) => ({ ...group })), notes: [] });
  const searchText = (text) => text.normalize('NFD').replace(/\p{M}/gu, '').replace(/[đĐ]/g, 'd').toLocaleLowerCase('en').trim();
  function matchingNotes(notes, query) {
    const needle = searchText(query);
    return notes.filter((note) => searchText(note.title + '\n' + note.content).includes(needle));
  }
  function quickNote(text, groupId) {
    const [title, ...body] = text.trim().split(/\r?\n/);
    if (!title) throw new Error('Enter a note before pressing Enter.');
    if (title.length > 200 || body.join('\n').length > 20000) throw new Error('Titles can have up to 200 characters; content up to 20,000.');
    const now = new Date().toISOString();
    return { id: crypto.randomUUID(), groupId, title, content: body.join('\n').trim(), createdAt: now, updatedAt: now };
  }
  function shouldSubmit(event) {
    return event.key === 'Enter' && !event.shiftKey && !event.isComposing && event.keyCode !== 229 && !event.repeat;
  }
  function validateBoard(value) {
    if (!value || value.version !== 1 || !Array.isArray(value.groups) ||
        value.groups.length > 30 || !Array.isArray(value.notes) || value.notes.length > 1000) throw new Error('Invalid notes data.');
    const groupIds = new Set();
    const groups = value.groups.map((group) => {
      if (!group || typeof group.id !== 'string' || !group.id || groupIds.has(group.id) ||
          typeof group.name !== 'string' || !group.name.trim() || group.name.length > 60) throw new Error('Invalid note group.');
      groupIds.add(group.id);
      return { id: group.id, name: group.name.trim() };
    });
    const noteIds = new Set();
    const validDate = (date) => typeof date === 'string' && Number.isFinite(Date.parse(date));
    const notes = value.notes.map((note) => {
      if (!note || typeof note.id !== 'string' || !note.id || noteIds.has(note.id) || !groupIds.has(note.groupId) ||
          typeof note.title !== 'string' || !note.title.trim() || note.title.length > 200 ||
          typeof note.content !== 'string' || note.content.length > 20000 ||
          !validDate(note.createdAt) || !validDate(note.updatedAt)) throw new Error('Invalid note.');
      noteIds.add(note.id);
      return { id: note.id, groupId: note.groupId, title: note.title.trim(), content: note.content,
        createdAt: note.createdAt, updatedAt: note.updatedAt };
    });
    return { version: 1, groups, notes };
  }
  function renameGroup(board, groupId, name) {
    name = name.trim();
    if (!board.groups.some((group) => group.id === groupId)) throw new Error('Group not found.');
    if (!name || name.length > 60) throw new Error('Group names must have 1 to 60 characters.');
    if (board.groups.some((group) => group.id !== groupId && searchText(group.name) === searchText(name))) {
      throw new Error('This group already exists.');
    }
    return validateBoard({ ...board, groups: board.groups.map((group) => group.id === groupId ? { ...group, name } : group) });
  }
  function removeGroup(board, groupId) {
    if (!board.groups.some((group) => group.id === groupId)) throw new Error('Group not found.');
    const groups = board.groups.filter((group) => group.id !== groupId);
    const hasNotes = board.notes.some((note) => note.groupId === groupId);
    if (hasNotes && !groups.length) groups.push({ id: crypto.randomUUID(), name: 'Ungrouped' });
    const notes = board.notes.map((note) => note.groupId === groupId ? { ...note, groupId: groups[0].id } : note);
    return validateBoard({ ...board, groups, notes });
  }
  function moveNote(board, noteId, groupId) {
    const note = board.notes.find((item) => item.id === noteId);
    if (!note) throw new Error('Note not found.');
    if (!board.groups.some((group) => group.id === groupId)) throw new Error('Group not found.');
    if (note.groupId === groupId) return board;
    return validateBoard({ ...board, notes: board.notes.map((item) => item.id === noteId ?
      { ...item, groupId, updatedAt: new Date().toISOString() } : item) });
  }
  const model = { emptyBoard, searchText, matchingNotes, quickNote, shouldSubmit, validateBoard, renameGroup, removeGroup, moveNote };
  if (typeof module !== 'undefined' && module.exports) module.exports = model;
  else root.QuickNotes = model;
})(typeof window === 'undefined' ? globalThis : window);

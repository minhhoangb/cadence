(() => {
  'use strict';
  const { emptyBoard, searchText, matchingNotes, quickNote, shouldSubmit, validateBoard, renameGroup, removeGroup, moveNote } = window.QuickNotes;
  const board = document.getElementById('notes-board');
  const search = document.getElementById('notes-search');
  const status = document.getElementById('notes-status');
  const miniInput = document.getElementById('mini-note-input');
  const miniStatus = document.getElementById('mini-note-status');
  const groupDialog = document.getElementById('note-group-dialog');
  const groupInput = document.getElementById('note-group-name');
  const groupError = document.getElementById('note-group-error');
  const dateFormat = new Intl.DateTimeFormat('en-US');
  let state = emptyBoard();
  let loadFailed = false;
  let inlineDraft = null;
  let noteDrag = null;
  try {
    const saved = localStorage.getItem('ocean_notes');
    if (saved !== null) state = validateBoard(JSON.parse(saved));
  } catch {
    loadFailed = true;
    status.textContent = 'Could not load notes. Reopen the app to try again; your saved data is preserved.';
  }

  function commit(next, refresh = true) {
    if (loadFailed) {
      status.textContent = 'Cannot save before existing data is loaded. Reopen the app to try again.';
      return false;
    }
    try {
      next = validateBoard(next);
      localStorage.setItem('ocean_notes', JSON.stringify(next));
    } catch {
      status.textContent = 'Could not save changes. Your draft is preserved; try saving again.';
      return false;
    }
    state = next;
    if (refresh) render();
    status.textContent = '';
    return true;
  }

  function changeNoteGroup(noteId, groupId) {
    if (!finishInline(false)) return false;
    try {
      const next = moveNote(state, noteId, groupId);
      if (next === state) return true;
      if (!commit(next)) return false;
      render(noteId);
      return true;
    } catch (error) { status.textContent = error.message; return false; }
  }

  function clearNoteDrag() {
    noteDrag?.ghost?.remove();
    noteDrag?.card.classList.remove('is-dragging');
    noteDrag = null;
    document.body.classList.remove('notes-dragging');
    board.querySelectorAll('.is-drop-target').forEach((column) => column.classList.remove('is-drop-target'));
  }
  document.addEventListener('pointermove', (event) => {
    if (!noteDrag || event.pointerId !== noteDrag.pointerId) return;
    if (!noteDrag.ghost) {
      if (Math.hypot(event.clientX - noteDrag.x, event.clientY - noteDrag.y) < 6) return;
      noteDrag.card.dataset.dragged = 'true';
      noteDrag.card.classList.add('is-dragging');
      noteDrag.ghost = document.createElement('div');
      noteDrag.ghost.className = 'note-drag-ghost';
      noteDrag.ghost.textContent = noteDrag.title;
      noteDrag.ghost.setAttribute('aria-hidden', 'true');
      document.body.append(noteDrag.ghost);
      document.body.classList.add('notes-dragging');
    }
    noteDrag.ghost.style.transform = `translate(${event.clientX + 12}px, ${event.clientY + 12}px)`;
    board.querySelectorAll('.is-drop-target').forEach((column) => column.classList.remove('is-drop-target'));
    const column = document.elementFromPoint(event.clientX, event.clientY)?.closest('.notes-column');
    if (column && board.contains(column) && column.dataset.groupId !== noteDrag.groupId) column.classList.add('is-drop-target');
  });
  document.addEventListener('pointerup', (event) => {
    if (!noteDrag || event.pointerId !== noteDrag.pointerId) return;
    const noteId = noteDrag.ghost ? noteDrag.noteId : '';
    const column = document.elementFromPoint(event.clientX, event.clientY)?.closest('.notes-column');
    clearNoteDrag();
    if (noteId && column && board.contains(column)) changeNoteGroup(noteId, column.dataset.groupId);
  });
  document.addEventListener('pointercancel', clearNoteDrag);
  document.addEventListener('keydown', (event) => { if (event.key === 'Escape') clearNoteDrag(); });
  window.addEventListener('blur', clearNoteDrag);

  function finishInline(focus = true) {
    if (!inlineDraft) return true;
    const draft = inlineDraft;
    const existing = state.notes.find((note) => note.id === draft.noteId);
    if (!draft.text.trim() || draft.text === draft.original) {
      inlineDraft = null;
      render(focus && existing ? existing.id : undefined);
      return true;
    }
    let note;
    try {
      note = quickNote(draft.text, draft.groupId);
      if (existing) Object.assign(note, { id: existing.id, createdAt: existing.createdAt });
    } catch (error) {
      status.textContent = error.message;
      draft.input.focus();
      return false;
    }
    if (!existing && state.notes.length >= 1000) {
      status.textContent = 'You have reached the 1,000-note limit.';
      draft.input.focus();
      return false;
    }
    const notes = existing ? state.notes.map((item) => item.id === note.id ? note : item) : [note, ...state.notes];
    inlineDraft = null;
    if (!commit({ ...state, notes })) {
      inlineDraft = draft;
      draft.input.focus();
      return false;
    }
    search.value = '';
    render(focus ? note.id : undefined);
    return true;
  }

  function openEditor(note, groupId) {
    if (!finishInline(false)) return;
    if (!note && state.notes.length >= 1000) { status.textContent = 'You have reached the 1,000-note limit.'; return; }
    if (!state.groups.length && !commit({ ...state, groups: emptyBoard().groups.slice(0, 1) })) return;
    const text = note ? note.title + (note.content ? '\n' + note.content : '') : '';
    inlineDraft = { noteId: note?.id, groupId: note ? note.groupId : groupId || state.groups[0].id, text, original: text, composing: false };
    search.value = '';
    render();
    inlineDraft.input.focus();
  }

  function inlineField(group) {
    const draft = inlineDraft;
    const editor = document.createElement('div');
    editor.className = 'note-editor';
    const input = document.createElement('textarea');
    input.className = 'note-inline-editor';
    input.placeholder = 'Note title...\nWrite more below';
    input.setAttribute('aria-label', draft.noteId ? 'Edit note in ' + group.name : 'New note in ' + group.name);
    input.setAttribute('aria-description', 'Enter to save, Shift+Enter for a new line, Escape to cancel.');
    input.value = draft.text;
    draft.input = input;
    input.addEventListener('input', () => { draft.text = input.value; });
    input.addEventListener('compositionstart', () => { draft.composing = true; });
    input.addEventListener('compositionend', () => { draft.composing = false; draft.text = input.value; });
    input.addEventListener('keydown', (event) => {
      if (event.key === 'Escape' && !event.isComposing) {
        event.preventDefault();
        const noteId = draft.noteId;
        inlineDraft = null;
        render(noteId);
        if (!noteId) document.getElementById('notes-add').focus();
      } else if (shouldSubmit(event)) {
        event.preventDefault();
        finishInline();
      }
    });
    input.addEventListener('blur', (event) => {
      if (event.relatedTarget?.closest('#notes-board, #notes-add')) return;
      setTimeout(() => {
        if (inlineDraft === draft && !draft.composing) finishInline(false);
      }, 0);
    });
    const footer = document.createElement('div');
    footer.className = 'note-editor-footer';
    const hint = document.createElement('span');
    hint.textContent = 'Enter to save · Shift+Enter for a new line';
    const actions = document.createElement('div');
    actions.className = 'note-editor-actions';
    const cancel = document.createElement('button');
    cancel.type = 'button'; cancel.className = 'notes-secondary'; cancel.textContent = 'Cancel';
    cancel.addEventListener('click', () => {
      const noteId = draft.noteId;
      inlineDraft = null;
      render(noteId);
      if (!noteId) document.getElementById('notes-add').focus();
    });
    const save = document.createElement('button');
    save.type = 'button'; save.className = 'notes-primary'; save.textContent = 'Save';
    save.addEventListener('click', () => finishInline());
    actions.append(cancel, save);
    footer.append(hint, actions);
    editor.append(input, footer);
    return editor;
  }

  function startGroupRename(groupId) {
    if (!finishInline(false)) return;
    const group = state.groups.find((item) => item.id === groupId);
    const column = [...board.children].find((element) => element.dataset.groupId === groupId);
    if (!group || !column) return;
    const heading = column.querySelector('h2');
    const nameButton = heading.querySelector('button');
    if (!nameButton) return;
    const input = document.createElement('input');
    input.className = 'notes-group-input';
    input.value = group.name;
    input.maxLength = 60;
    input.setAttribute('aria-label', 'Group name ' + group.name);
    let finished = false;
    function saveName() {
      if (finished) return;
      let next;
      try { next = renameGroup(state, groupId, input.value); }
      catch (error) { status.textContent = error.message; input.setAttribute('aria-invalid', 'true'); return; }
      if (!commit(next, false)) return;
      finished = true;
      const name = next.groups.find((item) => item.id === groupId).name;
      nameButton.textContent = name;
      nameButton.setAttribute('aria-label', 'Rename group ' + name);
      column.setAttribute('aria-label', name);
      const trash = column.querySelector('.notes-group-delete');
      trash.setAttribute('aria-label', 'Delete group ' + name);
      trash.title = 'Delete group ' + name;
      column.querySelector('.notes-add-in-group').setAttribute('aria-label', 'Add note to ' + name);
      board.querySelectorAll('.note-move-select option').forEach((option) => {
        if (option.value === groupId) option.textContent = name;
      });
      heading.replaceChildren(nameButton);
    }
    input.addEventListener('keydown', (event) => {
      if (event.isComposing || event.keyCode === 229) return;
      if (event.key === 'Enter') {
        event.preventDefault();
        saveName();
        if (finished) nameButton.focus();
      } else if (event.key === 'Escape') {
        event.preventDefault();
        finished = true;
        heading.replaceChildren(nameButton);
        nameButton.focus();
      }
    });
    input.addEventListener('blur', saveName);
    heading.replaceChildren(input);
    input.focus(); input.select();
  }

  function groupHeader(group, count) {
    const header = document.createElement('div');
    header.className = 'notes-column-header';
    const heading = document.createElement('h2');
    const name = document.createElement('button');
    name.type = 'button'; name.className = 'notes-group-name';
    name.textContent = group.name;
    name.setAttribute('aria-label', 'Rename group ' + group.name);
    name.addEventListener('click', () => startGroupRename(group.id));
    heading.append(name);
    const trash = document.createElement('button');
    trash.type = 'button'; trash.className = 'notes-group-delete';
    trash.setAttribute('aria-label', 'Delete group ' + group.name);
    trash.title = 'Delete group ' + group.name;
    trash.innerHTML = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3 6h18M9 6V4h6v2M5 6l1 14h12l1-14M10 10v6M14 10v6"/></svg>';
    trash.addEventListener('click', () => {
      if (!finishInline(false)) return;
      if (!state.groups.some((item) => item.id === group.id)) return;
      const next = removeGroup(state, group.id);
      if (commit(next)) document.getElementById('notes-add-group').focus();
    });
    const badge = document.createElement('span');
    badge.textContent = String(count);
    badge.setAttribute('aria-label', count + ' notes');
    const icon = document.createElement('span');
    icon.className = 'notes-group-icon';
    icon.setAttribute('aria-hidden', 'true');
    icon.innerHTML = '<svg viewBox="0 0 24 24"><path d="M3 7a2 2 0 0 1 2-2h5l2 2h7a2 2 0 0 1 2 2v10H3Z"/></svg>';
    header.append(icon, heading, badge, trash);
    return header;
  }

  function noteActions(note) {
    const menu = document.createElement('details');
    menu.className = 'note-actions';
    const summary = document.createElement('summary');
    summary.textContent = '···';
    summary.setAttribute('aria-label', 'Actions for ' + note.title);
    menu.append(summary);
    const actions = document.createElement('div');
    actions.className = 'note-actions-panel';
    const label = document.createElement('label');
    label.textContent = 'Move to group';
    const select = document.createElement('select');
    select.className = 'note-move-select';
    select.setAttribute('aria-label', 'Move note to group: ' + note.title);
    state.groups.forEach((group) => {
      const option = document.createElement('option');
      option.value = group.id; option.textContent = group.name;
      select.append(option);
    });
    select.value = note.groupId;
    select.addEventListener('change', () => {
      const groupId = select.value;
      if (!changeNoteGroup(note.id, groupId)) select.value = note.groupId;
    });
    label.append(select);
    const remove = document.createElement('button');
    remove.type = 'button'; remove.className = 'note-action-delete';
    remove.textContent = 'Delete note';
    remove.setAttribute('aria-label', 'Delete note ' + note.title);
    remove.addEventListener('click', () => {
      if (!finishInline(false)) return;
      if (commit({ ...state, notes: state.notes.filter((item) => item.id !== note.id) })) document.getElementById('notes-add').focus();
    });
    actions.append(label, remove);
    menu.append(actions);
    return menu;
  }

  function render(focusId) {
    clearNoteDrag();
    board.replaceChildren();
    const matches = matchingNotes(state.notes, search.value);
    document.getElementById('notes-overview').textContent = state.notes.length + ' notes · ' + state.groups.length + ' groups';
    document.getElementById('notes-empty').hidden = state.groups.length > 0;
    state.groups.forEach((group) => {
      const column = document.createElement('section');
      column.className = 'notes-column';
      column.dataset.groupId = group.id;
      column.setAttribute('aria-label', group.name);
      const notes = matches.filter((note) => note.groupId === group.id);
      column.append(groupHeader(group, notes.length));
      notes.forEach((note) => {
        const wrapper = document.createElement('div');
        wrapper.className = 'note-wrapper';
        if (inlineDraft?.noteId === note.id) wrapper.append(inlineField(group));
        else {
          const card = document.createElement('button');
          card.type = 'button'; card.className = 'note-card'; card.dataset.noteId = note.id;
          card.setAttribute('aria-label', 'Open note: ' + note.title);
          const title = document.createElement('span');
          title.className = 'note-card-title'; title.textContent = note.title;
          card.append(title);
          if (note.content) {
            const content = document.createElement('span');
            content.className = 'note-card-preview'; content.textContent = note.content;
            card.append(content);
          }
          const date = document.createElement('time');
          date.dateTime = note.createdAt; date.textContent = dateFormat.format(new Date(note.createdAt));
          card.append(date);
          card.title = 'Drag to another group · Click to edit';
          card.addEventListener('pointerdown', (event) => {
            if (event.button !== 0 || !event.isPrimary) return;
            delete card.dataset.dragged;
            noteDrag = { noteId: note.id, title: note.title, groupId: note.groupId, card,
              x: event.clientX, y: event.clientY, pointerId: event.pointerId };
            card.setPointerCapture(event.pointerId);
          });
          card.addEventListener('click', (event) => {
            if (event.detail !== 0 && card.dataset.dragged) {
              delete card.dataset.dragged;
              event.preventDefault();
              return;
            }
            openEditor(note);
          });
          wrapper.append(card);
          if (focusId === note.id) requestAnimationFrame(() => card.focus());
        }
        wrapper.append(noteActions(note));
        column.append(wrapper);
      });
      if (!notes.length && !(inlineDraft && inlineDraft.groupId === group.id)) {
        const empty = document.createElement('p');
        empty.className = 'notes-group-empty';
        empty.textContent = search.value.trim() ? 'No matching notes' : 'No notes yet';
        column.append(empty);
      }
      if (inlineDraft && !inlineDraft.noteId && inlineDraft.groupId === group.id) column.append(inlineField(group));
      const add = document.createElement('button');
      add.type = 'button'; add.className = 'notes-add-in-group'; add.textContent = '+ Note';
      add.hidden = !!inlineDraft && !inlineDraft.noteId && inlineDraft.groupId === group.id;
      add.setAttribute('aria-label', 'Add note to ' + group.name);
      add.addEventListener('click', () => openEditor(null, group.id));
      column.append(add);
      board.append(column);
    });
    document.getElementById('notes-no-results').hidden = !search.value.trim() || matches.length > 0;
    document.getElementById('notes-add-group').disabled = state.groups.length >= 30;
    document.getElementById('notes-add').disabled = state.notes.length >= 1000;
  }

  document.addEventListener('pointerdown', (event) => {
    if (inlineDraft && (!board.contains(event.target) || !event.target.closest('button, input, textarea, select, summary'))) finishInline(false);
  });
  document.addEventListener('click', (event) => {
    board.querySelectorAll('.note-actions[open]').forEach((menu) => {
      if (!menu.contains(event.target)) menu.open = false;
    });
  });
  miniInput.addEventListener('keydown', (event) => {
    if (!shouldSubmit(event)) return;
    event.preventDefault();
    if (!miniInput.value.trim() || !finishInline(false)) return;
    const groups = state.groups.length ? state.groups : emptyBoard().groups.slice(0, 1);
    let note;
    try { note = quickNote(miniInput.value, groups[0].id); }
    catch { miniStatus.textContent = 'Title: up to 200 characters. Body: up to 20,000.'; return; }
    if (state.notes.length >= 1000) { miniStatus.textContent = 'You have reached the 1,000-note limit.'; return; }
    if (!commit({ ...state, groups, notes: [note, ...state.notes] })) {
      miniStatus.textContent = loadFailed ? 'Notes could not be loaded. Reload the app to try again.' : 'Could not save. Your draft is still here. Try again.';
      return;
    }
    miniInput.value = ''; miniStatus.textContent = '';
    try { localStorage.setItem('mini_quick_note', ''); } catch { miniStatus.textContent = 'Note saved, but the draft could not be cleared.'; }
    search.value = '';
    document.querySelector('.nav-item[data-view="notes"]').click();
    render(note.id);
  });
  miniInput.addEventListener('input', () => { miniStatus.textContent = ''; });
  search.addEventListener('input', () => render());
  document.getElementById('notes-add').addEventListener('click', () => openEditor(null));
  document.getElementById('notes-add-group').addEventListener('click', () => {
    if (!finishInline(false)) return;
    groupInput.value = ''; groupError.textContent = '';
    groupDialog.showModal(); groupInput.focus();
  });
  document.getElementById('note-group-cancel').addEventListener('click', () => groupDialog.close());
  document.getElementById('note-group-form').addEventListener('submit', (event) => {
    event.preventDefault();
    const name = groupInput.value.trim();
    if (!name) { groupError.textContent = 'Enter a group name.'; return; }
    if (state.groups.length >= 30) { groupError.textContent = 'You can have up to 30 note groups.'; return; }
    if (state.groups.some((group) => searchText(group.name) === searchText(name))) { groupError.textContent = 'This group already exists.'; return; }
    if (!commit({ ...state, groups: [...state.groups, { id: crypto.randomUUID(), name }] })) {
      groupError.textContent = status.textContent;
      return;
    }
    groupDialog.close();
  });
  window.CadenceAgentAdapters = { ...window.CadenceAgentAdapters, notes: {
    read() {
      if (loadFailed) throw Object.assign(new Error('Notes storage could not be loaded.'), { code: 'storage_error' });
      const raw = localStorage.getItem('ocean_notes');
      if (raw !== null && JSON.stringify(validateBoard(JSON.parse(raw))) !== JSON.stringify(state)) throw Object.assign(new Error('Notes changed outside this view. Reopen the app.'), { code: 'conflict' });
      return state;
    },
    busy: () => !!inlineDraft || !!noteDrag || !!document.querySelector('dialog[open]') || document.activeElement?.matches('input, textarea, select, [contenteditable="true"]'),
    write: next => commit(next),
  } };
  render();
})();

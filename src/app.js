(() => {
  'use strict';

  // ---- Local preferences storage ----
  const store = {
    get(key, fallback) {
      try { return localStorage.getItem(key) ?? fallback; } catch { return fallback; }
    },
    set(key, value) {
      try { localStorage.setItem(key, value); } catch { /* ignore */ }
    },
  };

  // ---- Workspace Sidebar Navigation ----
  const navItems = document.querySelectorAll('.nav-item[data-view]');
  const views = document.querySelectorAll('.view');
  function showView(name) {
    navItems.forEach((b) => b.classList.toggle('active', b.dataset.view === name));
    views.forEach((v) => v.classList.toggle('active', v.dataset.view === name));
    if (name === 'finance') window.FinanceWorkspace?.activate();
    else window.FinanceWorkspace?.disposeView();
    store.set('view', name);
  }
  navItems.forEach((b) => b.addEventListener('click', () => showView(b.dataset.view)));
  showView(store.get('view', 'plan'));

  // ---- Mini Quick Note Widget: auto-save on input ----
  const miniNoteInput = document.getElementById('mini-note-input');
  if (miniNoteInput) {
    miniNoteInput.value = store.get('mini_quick_note', '');
    miniNoteInput.addEventListener('input', (e) => {
      store.set('mini_quick_note', e.target.value);
    });
  }

  // ---- Planner Tab Switching: Backlog / Reminders ----
  const tabPills = document.querySelectorAll('.tab-pill');
  tabPills.forEach((pill) => {
    pill.addEventListener('click', () => {
      tabPills.forEach((p) => {
        p.classList.remove('active');
        p.setAttribute('aria-selected', 'false');
      });
      pill.classList.add('active');
      pill.setAttribute('aria-selected', 'true');
      store.set('plan_tab', pill.dataset.tab);
      closeReminderCreator();
      syncPlannerGroups(); renderWeekTimeline();
    });
  });
  const savedTab = store.get('plan_tab', 'backlog');
  const activePill = document.querySelector(`.tab-pill[data-tab="${savedTab}"]`);
  if (activePill) {
    tabPills.forEach((p) => {
      p.classList.remove('active');
      p.setAttribute('aria-selected', 'false');
    });
    activePill.classList.add('active');
    activePill.setAttribute('aria-selected', 'true');
  }

  // ---- Planner Sub-sidebar Status Filters ----
  const filterItems = document.querySelectorAll('.filter-item');
  filterItems.forEach((item) => {
    item.addEventListener('click', () => {
      closeReminderCreator();
      setReminderGroupExpanded(item.dataset.filter);
      filterItems.forEach((f) => f.classList.remove('active'));
      item.classList.add('active');
      store.set('plan_filter', item.dataset.filter);
      selectedPlannerGroup = '';
      store.set('plan_group', '');
      syncPlannerGroups(); renderWeekTimeline();
    });
  });
  const savedFilter = store.get('plan_filter', 'overdue');
  const activeFilter = document.querySelector(`.filter-item[data-filter="${savedFilter}"]`);
  if (activeFilter) {
    filterItems.forEach((f) => f.classList.remove('active'));
    activeFilter.classList.add('active');
  }

  // ---- Backlog custom groups ----
  const plannerGroupSection = document.getElementById('planner-groups-section');
  const plannerGroupList = document.getElementById('planner-group-list');
  const plannerGroupForm = document.getElementById('planner-group-form');
  const plannerGroupInput = document.getElementById('planner-group-name');
  const plannerGroupAdd = document.getElementById('planner-group-add');
  const plannerGroupError = document.getElementById('planner-group-error');
  let plannerGroups = [];
  let plannerGroupsFailed = false;
  let tasksFailed = false;
  let hiddenPlannerFilters = [];
  const expandedReminderGroups = new Set();
  let reminderCreator = null;
  let reminderCreatorTrigger = null;
  let pickedReminderTaskId = '';
  let reminderDrag = null;
  let newPlannerGroupColor = window.PlannerGroups.DEFAULT_COLOR;
  try {
    const saved = localStorage.getItem('ocean_planner_groups');
    if (saved !== null) plannerGroups = window.PlannerGroups.validateGroups(JSON.parse(saved));
  } catch {
    plannerGroupsFailed = true;
    plannerGroupError.textContent = 'Could not load groups. Reopen the app to try again; your saved data is preserved.';
  }
  let selectedPlannerGroup = store.get('plan_group', '');
  if (!plannerGroups.some((group) => group.id === selectedPlannerGroup)) selectedPlannerGroup = '';

  function syncPlannerGroups() {
    const isBacklog = document.querySelector('.tab-pill.active')?.dataset.tab === 'backlog';
    plannerGroupSection.hidden = false;
    document.getElementById('plan-sub-sidebar').dataset.plannerTab = isBacklog ? 'backlog' : 'reminder';
    const selected = selectedPlannerGroup;
    filterItems.forEach((item) => item.classList.toggle('active', !selected && item.dataset.filter === store.get('plan_filter', 'overdue')));
    plannerGroupList.querySelectorAll('.planner-group-item').forEach((row) => {
      row.classList.toggle('active', row.dataset.groupId === selected);
      row.querySelector('.planner-group-filter').setAttribute('aria-pressed', String(row.dataset.groupId === selected));
    });
    renderReminderTasks();
  }
  function persistPlannerGroups(next) {
    if (plannerGroupsFailed) return false;
    try { localStorage.setItem('ocean_planner_groups', JSON.stringify(next)); }
    catch { plannerGroupError.textContent = 'Could not save the group. Try again.'; return false; }
    plannerGroups = next;
    plannerGroupError.textContent = '';
    return true;
  }

  function buildPlannerColors(container, name, selected, apply) {
    window.PlannerGroups.COLORS.forEach((color) => {
      const label = document.createElement('label');
      label.className = 'planner-color-option';
      label.title = color.name;
      const input = document.createElement('input');
      input.type = 'radio'; input.name = name; input.value = color.value;
      input.checked = color.value === selected;
      input.setAttribute('aria-label', color.name);
      input.addEventListener('change', () => { if (input.checked) apply(color.value); });
      const chip = document.createElement('span');
      chip.className = 'planner-color-chip';
      chip.style.backgroundColor = color.value;
      chip.setAttribute('aria-hidden', 'true');
      label.append(input, chip);
      container.append(label);
    });
  }
  buildPlannerColors(document.getElementById('planner-new-colors'), 'planner-new-color', newPlannerGroupColor, (color) => {
    newPlannerGroupColor = color;
  });

  function createReminderAddButton(label, filter = '', groupId = '') {
    const add = document.createElement('button');
    add.type = 'button';
    add.className = 'planner-reminder-add';
    add.textContent = '+ Add task';
    add.setAttribute('aria-label', 'Add task to ' + label);
    add.title = 'Add task to ' + label;
    add.addEventListener('click', () => {
      closeReminderCreator();
      const preset = window.PlannerGroups.reminderDefaults(filter);
      selectedPlannerGroup = groupId;
      store.set('plan_group', groupId);
      if (filter) store.set('plan_filter', filter);
      setReminderGroupExpanded(filter, groupId, true);
      syncPlannerGroups();
      reminderCreatorTrigger = add;
      reminderCreator = createTaskCreator({ ...preset, groupId, filter }, closeReminderCreator, () => {
        closeReminderCreator(); renderWeekTimeline();
      }, true);
      reminderCreator.classList.add('planner-reminder-creator');
      const row = add.closest('.planner-status-item, .planner-group-item');
      row.after(reminderCreator);
      reminderCreator.querySelector('input').focus();
    });
    return add;
  }

  function closeReminderCreator() {
    if (!reminderCreator) return;
    reminderCreator.remove();
    reminderCreator = null;
    reminderCreatorTrigger?.focus();
    reminderCreatorTrigger = null;
  }

  function openReminderEditor(task, item, trigger) {
    closeReminderCreator();
    clearReminderDrag();
    reminderCreatorTrigger = trigger;
    const row = item.parentElement.previousElementSibling;
    const reminderKey = JSON.stringify([item.parentElement.dataset.reminderDropFilter || '', item.parentElement.dataset.reminderDropGroup || '']);
    reminderCreator = document.createElement('li');
    reminderCreator.className = 'planner-reminder-editor';
    reminderCreator.dataset.taskId = task.id;
    reminderCreator.dataset.reminderKey = reminderKey;
    const editor = createTaskCreator(task, closeReminderCreator, () => {
      closeReminderCreator();
      renderWeekTimeline();
      const updatedTrigger = [...document.querySelectorAll('.planner-reminder-edit')]
        .find((button) => button.dataset.taskId === task.id && !button.closest('ul').hidden &&
          JSON.stringify([button.closest('ul').dataset.reminderDropFilter || '', button.closest('ul').dataset.reminderDropGroup || '']) === reminderKey);
      (updatedTrigger || row?.querySelector('button'))?.focus();
    }, true, (title, level) => {
      if (task.projectId) {
        return window.ProjectWorkspace?.editTask(task.projectId, task.projectTaskId, title, level) || false;
      }
      const tasks = loadTasks();
      const index = tasks.findIndex((current) => current.id === task.id);
      if (index < 0) return false;
      tasks[index] = { ...tasks[index], title, level };
      return saveTasks(tasks);
    });
    editor.classList.add('planner-reminder-creator');
    editor.setAttribute('role', 'group');
    editor.setAttribute('aria-label', 'Edit task ' + task.title);
    reminderCreator.append(editor);
    item.after(reminderCreator);
    editor.querySelector('input').focus();
    editor.querySelector('input').select();
  }

  function setReminderGroupExpanded(filter = '', groupId = '', expanded) {
    if (document.querySelector('.tab-pill.active')?.dataset.tab !== 'reminder') return;
    const key = JSON.stringify([filter, groupId]);
    if (expanded ?? !expandedReminderGroups.has(key)) expandedReminderGroups.add(key);
    else expandedReminderGroups.delete(key);
  }

  function renderReminderTasks() {
    const editingFocus = reminderCreator?.contains(document.activeElement) ? document.activeElement : null;
    document.querySelectorAll('.planner-reminder-tasks').forEach((list) => list.remove());
    const allTasks = loadLibraryTasks();
    const today = toDateString(new Date());
    const isReminder = document.querySelector('.tab-pill.active')?.dataset.tab === 'reminder';
    let listIndex = 0;
    const renderList = (row, tasks, label) => {
      const key = JSON.stringify([row.dataset.reminderDropFilter || '', row.dataset.reminderDropGroup || '']);
      const expanded = expandedReminderGroups.has(key);
      const list = document.createElement('ul');
      list.id = 'planner-reminder-list-' + listIndex++;
      list.hidden = !expanded;
      row.querySelectorAll('.filter-item, .planner-group-filter, .planner-group-name').forEach((control) => {
        if (isReminder) {
          control.setAttribute('aria-expanded', String(expanded));
          control.setAttribute('aria-controls', list.id);
        } else {
          control.removeAttribute('aria-expanded');
          control.removeAttribute('aria-controls');
        }
      });
      row.querySelector('.planner-group-name')?.setAttribute('aria-label',
        (isReminder ? 'Toggle tasks in ' : 'Rename Backlog group ') + label);
      if (!tasks.length) {
        const empty = document.createElement('li');
        empty.className = 'planner-reminder-empty';
        empty.textContent = 'No tasks in this group.';
        list.append(empty);
      }
      list.className = 'planner-reminder-tasks';
      list.setAttribute('aria-label', label);
      Object.assign(list.dataset, row.dataset);
      tasks.forEach((task) => {
        const item = document.createElement('li');
        item.className = 'planner-reminder-row';
        item.dataset.taskId = task.id;
        const handle = document.createElement('button');
        handle.type = 'button';
        handle.className = 'planner-reminder-task' + (task.completed ? ' completed' : '');
        handle.dataset.taskId = task.id;
        handle.title = task.projectId
          ? 'Drag onto a day to schedule. Click to open its scheduled day. Press Enter to pick up, Tab to a day, then Enter to drop. Escape cancels.'
          : 'Drag onto a day or group. Press Enter to pick up, Tab to a destination, then Enter to drop. Escape cancels.';
        handle.setAttribute('aria-pressed', String(pickedReminderTaskId === task.id));
        let dragged = false;
        handle.addEventListener('pointerdown', (event) => {
          if (event.button !== 0) return;
          dragged = false;
          reminderDrag = { taskId: task.id, projectId: task.projectId, title: task.title,
            x: event.clientX, y: event.clientY, pointerId: event.pointerId, onDrag: () => { dragged = true; } };
          handle.setPointerCapture(event.pointerId);
        });
        handle.addEventListener('keydown', (event) => {
          if (!['Enter', ' '].includes(event.key) || event.repeat) return;
          event.preventDefault(); event.stopPropagation();
          const alreadyPicked = pickedReminderTaskId === task.id;
          clearReminderDrag();
          if (!alreadyPicked) {
            pickedReminderTaskId = task.id;
            handle.setAttribute('aria-pressed', 'true');
            document.body.classList.add('planner-task-dragging');
          }
        });
        const edit = document.createElement('button');
        edit.type = 'button';
        edit.className = 'planner-reminder-edit';
        edit.dataset.taskId = task.id;
        edit.title = 'Edit task';
        edit.setAttribute('aria-label', 'Edit task ' + task.title);
        edit.innerHTML = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="m15 5 4 4M4 20l4-1L20 7a2.8 2.8 0 0 0-4-4L4 15z"/></svg>';
        edit.addEventListener('click', () => openReminderEditor(task, item, edit));
        const remove = document.createElement('button');
        remove.type = 'button';
        remove.className = 'planner-reminder-delete';
        remove.title = task.projectId ? 'Delete task' : 'Remove task from group';
        remove.setAttribute('aria-label', task.projectId ? 'Delete task ' + task.title
          : 'Remove task ' + task.title + ' from group ' + label);
        remove.innerHTML = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M18 6L6 18M6 6l12 12"/></svg>';
        remove.addEventListener('click', () => {
          let saved;
          if (task.projectId) saved = window.ProjectWorkspace?.deleteTask(task.projectId, task.projectTaskId) || false;
          else {
            const tasks = loadTasks().map((current) => current.id === task.id
              ? window.PlannerGroups.removeFromGroup(current, row.dataset.reminderDropFilter || '', row.dataset.reminderDropGroup || '')
              : current);
            saved = saveTasks(tasks);
          }
          if (!saved) {
            plannerGroupError.textContent = 'Could not remove the task. Try again.';
            return;
          }
          if (pickedReminderTaskId === task.id || reminderDrag?.taskId === task.id) clearReminderDrag();
          plannerGroupError.textContent = '';
          renderWeekTimeline();
          row.querySelector('button')?.focus();
        });
        if (task.projectId) {
          const title = document.createElement('span');
          title.className = 'task-title';
          title.append(task.title);
          const source = document.createElement('span');
          source.className = 'task-project-label';
          const weekdays = task.reminderDates.map((date) => new Date(date + 'T12:00:00').toLocaleDateString('en-US', { weekday: 'short' }));
          source.textContent = task.projectTitle + ' · ' + weekdays.map((day) => day[0]).join(', ');
          source.title = task.projectTitle + ' · ' + weekdays.join(', ');
          title.append(source);
          handle.append(title);
          handle.insertAdjacentHTML('beforeend', renderLevelBadge(task.level, false));
          handle.addEventListener('click', () => {
            if (dragged) return;
            weekOffset = 0;
            setFocusedPlannerDay(task.dateStr);
          });
          item.append(handle, edit, remove);
          list.append(item);
          return;
        }
        const title = document.createElement('span');
        title.className = 'task-title';
        title.textContent = task.title;
        handle.append(title);
        handle.insertAdjacentHTML('beforeend', renderLevelBadge(task.level, false));
        item.append(handle, edit, remove);
        list.append(item);
      });
      if (reminderCreator?.dataset.reminderKey === key) {
        const editedRow = [...list.children].find((item) => item.dataset.taskId === reminderCreator.dataset.taskId);
        if (editedRow) {
          editedRow.after(reminderCreator);
          reminderCreatorTrigger = editedRow.querySelector('.planner-reminder-edit');
        }
      }
      row.after(list);
    };
    filterItems.forEach((item) => {
      if (hiddenPlannerFilters.includes(item.dataset.filter)) return;
      renderList(item.closest('.planner-status-item'), window.PlannerGroups.libraryTasks(allTasks, item.dataset.filter, '', today), item.querySelector('.filter-label').textContent);
    });
    plannerGroupList.querySelectorAll('.planner-group-item').forEach((row) => {
      renderList(row, window.PlannerGroups.libraryTasks(allTasks, '', row.dataset.groupId, today), row.querySelector('.planner-group-name, .planner-group-edit').textContent);
    });
    if (editingFocus?.isConnected) editingFocus.focus({ preventScroll: true });
  }

  const reminderDropSelector = '[data-reminder-drop-date], [data-reminder-drop-filter], [data-reminder-drop-group]';
  function clearReminderDrag() {
    reminderDrag?.ghost?.remove();
    reminderDrag = null;
    pickedReminderTaskId = '';
    document.body.classList.remove('planner-task-dragging');
    document.querySelectorAll('.planner-drop-over').forEach((target) => target.classList.remove('planner-drop-over'));
    document.querySelectorAll('.planner-reminder-task[aria-pressed="true"]').forEach((handle) => handle.setAttribute('aria-pressed', 'false'));
  }
  function dropReminderTask(taskId, target) {
    const tasks = loadTasks();
    const index = tasks.findIndex((task) => task.id === taskId);
    const task = tasks[index] || loadLibraryTasks().find((item) => item.id === taskId);
    if (!task || !target) return;
    try {
      if (task.projectId) {
        if (!target.dataset.reminderDropDate) return;
        if (!window.ProjectWorkspace?.assignDay(task.projectId, task.projectTaskId, target.dataset.reminderDropDate)) {
          throw new Error('Could not save the project task schedule. Try again.');
        }
      } else if (target.dataset.reminderDropDate) {
        const scheduled = window.PlannerGroups.scheduleTask(tasks[index], target.dataset.reminderDropDate);
        if (scheduled.id === tasks[index].id) tasks[index] = scheduled;
        else tasks.push(scheduled);
      } else {
        const groupId = target.dataset.reminderDropGroup || '';
        if (groupId && !plannerGroups.some((group) => group.id === groupId)) return;
        tasks[index] = window.PlannerGroups.copyToGroup(tasks[index], target.dataset.reminderDropFilter || '', groupId);
      }
      if (!task.projectId && !saveTasks(tasks)) throw new Error('Could not save the task. Try again.');
      plannerGroupError.textContent = '';
      if (target.dataset.reminderDropDate) setFocusedPlannerDay(target.dataset.reminderDropDate);
      else renderWeekTimeline();
    } catch (error) { plannerGroupError.textContent = error.message; }
  }
  document.addEventListener('pointermove', (event) => {
    if (!reminderDrag || reminderDrag.pointerId !== event.pointerId) return;
    if (!reminderDrag.ghost) {
      if (Math.hypot(event.clientX - reminderDrag.x, event.clientY - reminderDrag.y) < 6) return;
      reminderDrag.onDrag();
      pickedReminderTaskId = reminderDrag.taskId;
      reminderDrag.ghost = document.createElement('div');
      reminderDrag.ghost.className = 'planner-task-drag-ghost';
      reminderDrag.ghost.textContent = reminderDrag.title;
      document.body.append(reminderDrag.ghost);
      document.body.classList.add('planner-task-dragging');
    }
    reminderDrag.ghost.style.transform = `translate(${event.clientX + 12}px, ${event.clientY + 12}px)`;
    document.querySelectorAll('.planner-drop-over').forEach((target) => target.classList.remove('planner-drop-over'));
    const target = document.elementFromPoint(event.clientX, event.clientY)?.closest(reminderDropSelector);
    if (!reminderDrag.projectId || target?.dataset.reminderDropDate) target?.classList.add('planner-drop-over');
  });
  document.addEventListener('pointerup', (event) => {
    if (!reminderDrag || reminderDrag.pointerId !== event.pointerId) return;
    const taskId = reminderDrag.ghost ? reminderDrag.taskId : '';
    const target = document.elementFromPoint(event.clientX, event.clientY)?.closest(reminderDropSelector);
    clearReminderDrag();
    if (taskId) dropReminderTask(taskId, target);
  });
  document.addEventListener('pointercancel', clearReminderDrag);
  document.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') { clearReminderDrag(); return; }
    if (!pickedReminderTaskId || !['Enter', ' '].includes(event.key) || event.repeat) return;
    if (event.target.closest('.planner-reminder-task, .planner-reminder-edit, .planner-reminder-delete')) return;
    const target = event.target.closest(reminderDropSelector);
    if (!target) return;
    event.preventDefault(); event.stopPropagation();
    const taskId = pickedReminderTaskId;
    clearReminderDrag();
    dropReminderTask(taskId, target);
  }, true);

  function initializePlannerStatusControls() {
    let failed = false;
    try {
      const saved = localStorage.getItem('ocean_planner_hidden_filters');
      if (saved !== null) hiddenPlannerFilters = window.PlannerGroups.validateHiddenFilters(JSON.parse(saved));
    } catch {
      failed = true;
      plannerGroupError.textContent = 'Could not load status preferences. Reopen the app to try again.';
    }
    const updateFallback = () => {
      if (!hiddenPlannerFilters.includes(store.get('plan_filter', 'overdue'))) return;
      const first = [...filterItems].find((item) => !hiddenPlannerFilters.includes(item.dataset.filter));
      store.set('plan_filter', first ? first.dataset.filter : '');
    };
    filterItems.forEach((item) => {
      const wrapper = document.createElement('div');
      wrapper.className = 'planner-status-item';
      wrapper.dataset.reminderDropFilter = item.dataset.filter;
      wrapper.hidden = hiddenPlannerFilters.includes(item.dataset.filter);
      item.before(wrapper); wrapper.append(item);
      const remove = document.createElement('button');
      remove.type = 'button';
      remove.className = 'planner-group-delete planner-status-delete';
      const label = item.querySelector('.filter-label').textContent;
      remove.setAttribute('aria-label', 'Delete item ' + label);
      remove.title = 'Delete item ' + label;
      remove.disabled = failed;
      remove.innerHTML = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3 6h18M9 6V4h6v2M5 6l1 14h12l1-14M10 10v6M14 10v6"/></svg>';
      remove.addEventListener('click', () => {
        const next = window.PlannerGroups.validateHiddenFilters([...hiddenPlannerFilters, item.dataset.filter]);
        try { localStorage.setItem('ocean_planner_hidden_filters', JSON.stringify(next)); }
        catch { plannerGroupError.textContent = 'Could not save changes. Try again.'; return; }
        hiddenPlannerFilters = next;
        wrapper.hidden = true;
        plannerGroupError.textContent = '';
        updateFallback();
        syncPlannerGroups(); renderWeekTimeline();
        plannerGroupAdd.focus();
      });
      wrapper.append(remove, createReminderAddButton(label, item.dataset.filter));
    });
    updateFallback();
  }

  function renderPlannerGroups() {
    plannerGroupAdd.disabled = plannerGroupsFailed || plannerGroups.length >= 30;
    plannerGroupList.replaceChildren();
    plannerGroups.forEach((group) => {
      const row = document.createElement('div');
      row.className = 'filter-item planner-group-item';
      row.dataset.groupId = group.id;
      row.dataset.reminderDropGroup = group.id;
      const select = document.createElement('button');
      select.type = 'button';
      select.className = 'planner-group-filter';
      select.setAttribute('aria-label', 'Filter group ' + group.name);
      select.addEventListener('click', () => {
        closeReminderCreator();
        setReminderGroupExpanded('', group.id);
        selectedPlannerGroup = selectedPlannerGroup === group.id ? '' : group.id;
        store.set('plan_group', selectedPlannerGroup);
        showView('plan');
        syncPlannerGroups(); renderWeekTimeline();
      });
      const colorPicker = document.createElement('details');
      colorPicker.className = 'planner-group-color';
      const colorToggle = document.createElement('summary');
      colorToggle.setAttribute('aria-label', 'Change Backlog group color ' + group.name);
      colorToggle.title = 'Change group color';
      const dot = document.createElement('span');
      dot.className = 'status-dot planner-group-dot';
      dot.style.backgroundColor = group.color;
      dot.setAttribute('aria-hidden', 'true');
      colorToggle.append(dot);
      const colors = document.createElement('fieldset');
      colors.className = 'planner-color-popover';
      const legend = document.createElement('legend');
      legend.textContent = 'Group color';
      const options = document.createElement('div');
      options.className = 'planner-color-options';
      buildPlannerColors(options, 'planner-color-' + group.id, group.color, (color) => {
        const next = window.PlannerGroups.setGroupColor(plannerGroups, group.id, color);
        if (!persistPlannerGroups(next)) return;
        dot.style.backgroundColor = color;
        colorPicker.open = false;
        colorToggle.focus();
      });
      colors.append(legend, options);
      colorPicker.append(colorToggle, colors);
      const name = document.createElement('button');
      name.type = 'button';
      name.className = 'filter-label planner-group-name';
      name.textContent = group.name;
      name.setAttribute('aria-label', 'Rename Backlog group ' + group.name);
      name.addEventListener('click', () => {
        if (document.querySelector('.tab-pill.active')?.dataset.tab === 'reminder') {
          select.click();
          return;
        }
        const input = document.createElement('input');
        input.type = 'text';
        input.className = 'filter-label planner-group-edit';
        input.value = name.textContent;
        input.maxLength = 60;
        input.setAttribute('aria-label', 'Backlog group name ' + name.textContent);
        let finished = false;
        function saveName() {
          if (finished) return;
          let next;
          try { next = window.PlannerGroups.renameGroup(plannerGroups, group.id, input.value); }
          catch (error) { plannerGroupError.textContent = error.message; input.setAttribute('aria-invalid', 'true'); return; }
          if (!persistPlannerGroups(next)) return;
          finished = true;
          const newName = next.find((item) => item.id === group.id).name;
          name.textContent = newName;
          name.setAttribute('aria-label', 'Rename Backlog group ' + newName);
          select.setAttribute('aria-label', 'Filter group ' + newName);
          colorToggle.setAttribute('aria-label', 'Change Backlog group color ' + newName);
          remove.setAttribute('aria-label', 'Delete Backlog group ' + newName);
          remove.title = 'Delete group ' + newName;
          addTask.setAttribute('aria-label', 'Add task to ' + newName);
          addTask.title = 'Add task to ' + newName;
          document.querySelectorAll('.task-group-field option').forEach((option) => {
            if (option.value === group.id) option.textContent = newName;
          });
          input.replaceWith(name);
        }
        input.addEventListener('keydown', (event) => {
          if (event.isComposing || event.keyCode === 229) return;
          if (event.key === 'Enter') {
            event.preventDefault();
            saveName();
            if (finished) name.focus();
          } else if (event.key === 'Escape') {
            event.preventDefault();
            finished = true;
            plannerGroupError.textContent = '';
            input.replaceWith(name);
            name.focus();
          }
        });
        input.addEventListener('blur', saveName);
        name.replaceWith(input);
        input.focus(); input.select();
      });
      const count = document.createElement('span');
      count.className = 'filter-count'; count.textContent = '0';
      const remove = document.createElement('button');
      remove.type = 'button';
      remove.className = 'planner-group-delete';
      remove.setAttribute('aria-label', 'Delete Backlog group ' + group.name);
      remove.title = 'Delete group ' + group.name;
      remove.innerHTML = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3 6h18M9 6V4h6v2M5 6l1 14h12l1-14M10 10v6M14 10v6"/></svg>';
      remove.addEventListener('click', () => {
        const next = window.PlannerGroups.removeGroup(plannerGroups, group.id);
        if (!persistPlannerGroups(next)) return;
        if (selectedPlannerGroup === group.id) {
          selectedPlannerGroup = '';
          store.set('plan_group', '');
        }
        // Keep task records; removed group IDs no longer filter them out of the full list.
        renderPlannerGroups(); updateCategoryCounts(); renderWeekTimeline();
        plannerGroupAdd.focus();
      });
      const addTask = createReminderAddButton(group.name, '', group.id);
      row.append(select, colorPicker, name, count, remove, addTask);
      plannerGroupList.append(row);
    });
    syncPlannerGroups();
  }

  function closePlannerGroupForm() {
    if (!plannerGroupsFailed) plannerGroupError.textContent = '';
    plannerGroupForm.hidden = true;
    plannerGroupAdd.hidden = false;
    plannerGroupInput.value = '';
    newPlannerGroupColor = window.PlannerGroups.DEFAULT_COLOR;
    document.querySelectorAll('#planner-new-colors input').forEach((input) => { input.checked = input.value === newPlannerGroupColor; });
    plannerGroupAdd.focus();
  }
  plannerGroupAdd.addEventListener('click', () => {
    if (plannerGroupsFailed) return;
    plannerGroupForm.hidden = false;
    plannerGroupAdd.hidden = true;
    plannerGroupInput.focus();
  });
  plannerGroupForm.addEventListener('keydown', (event) => {
    if (event.key === 'Escape' && !event.isComposing) { event.preventDefault(); closePlannerGroupForm(); }
  });
  document.getElementById('planner-group-cancel').addEventListener('click', closePlannerGroupForm);
  plannerGroupForm.addEventListener('submit', (event) => {
    event.preventDefault();
    if (plannerGroupsFailed) return;
    let next;
    try { next = window.PlannerGroups.addGroup(plannerGroups, plannerGroupInput.value, newPlannerGroupColor); }
    catch (error) { plannerGroupError.textContent = error.message; return; }
    if (!persistPlannerGroups(next)) return;
    selectedPlannerGroup = next[next.length - 1].id;
    store.set('plan_group', selectedPlannerGroup);
    plannerGroupError.textContent = '';
    closePlannerGroupForm();
    showView('plan');
    renderPlannerGroups(); updateCategoryCounts(); renderWeekTimeline();
  });

  document.addEventListener('click', (event) => {
    plannerGroupList.querySelectorAll('.planner-group-color[open]').forEach((picker) => {
      if (!picker.contains(event.target)) picker.open = false;
    });
  });
  plannerGroupList.addEventListener('keydown', (event) => {
    if (event.key !== 'Escape') return;
    plannerGroupList.querySelectorAll('.planner-group-color[open]').forEach((picker) => {
      event.preventDefault();
      picker.open = false;
      picker.querySelector('summary').focus();
    });
  });

  // ---- Appearance & Theme settings ----
  function bindRadio(name, key, fallback, apply) {
    const value = store.get(key, fallback);
    document.querySelectorAll(`input[name="${name}"]`).forEach((input) => {
      input.checked = input.value === value;
      input.addEventListener('change', () => {
        if (!input.checked) return;
        store.set(key, input.value);
        apply(input.value);
      });
    });
    apply(value);
  }

  const bg = window.Background;
  if (bg) {
    bindRadio('theme', 'theme', 'system', (v) => bg.setTheme(v));

    // Quick toggle: switch to opposite of current active mode
    const toggle = document.getElementById('theme-toggle');
    const label = document.getElementById('theme-label');
    const syncLabel = (theme) => {
      if (label) label.textContent = theme === 'dark' ? 'Light Mode' : 'Dark Mode';
    };
    bg.onThemeChange(syncLabel);
    syncLabel(bg.theme);
    if (toggle) {
      toggle.addEventListener('click', () => {
        const next = bg.theme === 'dark' ? 'light' : 'dark';
        store.set('theme', next);
        document.querySelectorAll('input[name="theme"]').forEach((i) => { i.checked = i.value === next; });
        bg.setTheme(next);
      });
    }
  }

  // ---- Real-time Clock: updates each minute on the zero-second mark ----
  const timeEl = document.getElementById('clock-time');
  const dateEl = document.getElementById('clock-date');
  const timeFmt = new Intl.DateTimeFormat('en-US', { hour: '2-digit', minute: '2-digit', hour12: false });
  const dateFmt = new Intl.DateTimeFormat('en-US', { weekday: 'long', month: 'short', day: 'numeric' });
  function tickClock() {
    const now = new Date();
    if (timeEl) timeEl.textContent = timeFmt.format(now);
    if (dateEl) dateEl.textContent = dateFmt.format(now);
    refreshTaskDay();
    setTimeout(tickClock, 60000 - (now.getSeconds() * 1000 + now.getMilliseconds()) + 50);
  }
  let lastTaskDay = toDateString(new Date());
  function refreshTaskDay() {
    const today = toDateString(new Date());
    if (today === lastTaskDay) return;
    lastTaskDay = today;
    if (timeEl) timeEl.textContent = timeFmt.format(new Date());
    if (dateEl) dateEl.textContent = dateFmt.format(new Date());
    updateCategoryCounts(); renderWeekTimeline();
    document.dispatchEvent(new Event('planner-tasks-changed'));
  }
  window.addEventListener('focus', refreshTaskDay);
  document.addEventListener('visibilitychange', () => { if (!document.hidden) refreshTaskDay(); });

  // ---- Quản lý công việc & phân loại mức độ (Easy / Medium / Hard) ----
  function toDateString(d) {
    const y = String(d.getFullYear()).padStart(4, '0');
    const m = String(d.getMonth() + 1).padStart(2, '0');
    const day = String(d.getDate()).padStart(2, '0');
    return `${y}-${m}-${day}`;
  }

  function loadTasks() {
    try {
      const saved = JSON.parse(localStorage.getItem('ocean_tasks') || '[]');
      const tasks = window.PlannerGroups.normalizeTasks(saved);
      if (tasks.some((task, index) => task !== saved[index])) {
        try { localStorage.setItem('ocean_tasks', JSON.stringify(tasks)); }
        catch { plannerGroupError.textContent = 'Could not update the task. Try again.'; }
      }
      return tasks;
    } catch {
      tasksFailed = true;
      plannerGroupError.textContent = 'Could not load tasks. Your saved data is preserved.';
      return [];
    }
  }

  function saveTasks(tasks) {
    if (tasksFailed) return false;
    try {
      localStorage.setItem('ocean_tasks', JSON.stringify(tasks));
    } catch { return false; }
    updateCategoryCounts();
    document.dispatchEvent(new Event('planner-tasks-changed'));
    return true;
  }

  function loadLibraryTasks() {
    // Recurring project assignments are derived for this week, without saved copies.
    const monday = window.WeekNavigation.describeWeek(0).monday;
    return loadTasks().concat(window.ProjectWorkspace?.getTasksForWeek(monday) || []);
  }

  function updateCategoryCounts() {
    const tasks = loadLibraryTasks();
    const todayStr = toDateString(new Date());
    window.PlannerGroups.DEFAULT_FILTERS.forEach((filter) => {
      const count = window.PlannerGroups.libraryTasks(tasks, filter, '', todayStr).length;
      const el = document.querySelector(`.filter-item[data-filter="${filter}"] .filter-count`);
      if (el) el.textContent = String(count);
    });
    plannerGroupList.querySelectorAll('.planner-group-item').forEach((button) => {
      const count = window.PlannerGroups.libraryTasks(tasks, '', button.dataset.groupId, todayStr).length;
      button.querySelector('.filter-count').textContent = String(count);
    });
    renderReminderTasks();
  }

  function renderLevelBadge(level, showLabel = true) {
    const dots = {
      easy: '<span class="level-dot filled"></span><span class="level-dot"></span><span class="level-dot"></span>',
      medium: '<span class="level-dot filled"></span><span class="level-dot filled"></span><span class="level-dot"></span>',
      hard: '<span class="level-dot filled"></span><span class="level-dot filled"></span><span class="level-dot filled"></span>',
    };
    const labels = { easy: 'Easy', medium: 'Medium', hard: 'Hard' };
    const lvl = ['easy', 'medium', 'hard'].includes(level) ? level : 'medium';
    return `
      <span class="level-badge" role="img" aria-label="Difficulty: ${labels[lvl]}" title="Difficulty: ${labels[lvl]}">
        <span class="level-dots" aria-hidden="true">${dots[lvl]}</span>
        ${showLabel ? `<span class="level-label" aria-hidden="true">${labels[lvl]}</span>` : ''}
      </span>
    `;
  }

  function createTaskCreator(initialPreset, onClose, onSave, fixedGroup = false, updateTask = null) {
    const creatorEl = document.createElement('div');
    creatorEl.className = 'task-creator-box';
    let selectedDiff = initialPreset.level;

    creatorEl.innerHTML = `
      <input type="text" class="task-creator-input" placeholder="Task title..." aria-label="Task title" maxlength="500" />
      <div class="task-creator-controls">
        <div class="difficulty-selector">
          <button type="button" class="diff-option" data-diff="easy">
            <span class="level-dots"><span class="level-dot filled"></span><span class="level-dot"></span><span class="level-dot"></span></span>
            <span>Easy</span>
          </button>
          <button type="button" class="diff-option selected" data-diff="medium">
            <span class="level-dots"><span class="level-dot filled"></span><span class="level-dot filled"></span><span class="level-dot"></span></span>
            <span>Medium</span>
          </button>
          <button type="button" class="diff-option" data-diff="hard">
            <span class="level-dots"><span class="level-dot filled"></span><span class="level-dot filled"></span><span class="level-dot filled"></span></span>
            <span>Hard</span>
          </button>
        </div>
        <div class="creator-actions">
          <button type="button" class="creator-btn cancel">Cancel</button>
          <button type="button" class="creator-btn save">Add</button>
        </div>
      </div>
    `;

    let taskGroupSelect = null;
    if (!fixedGroup) {
      const label = document.createElement('label');
      label.className = 'task-group-field';
      label.append('Group');
      taskGroupSelect = document.createElement('select');
      taskGroupSelect.setAttribute('aria-label', 'Task group');
      const ungrouped = document.createElement('option');
      ungrouped.value = ''; ungrouped.textContent = 'No group';
      taskGroupSelect.append(ungrouped);
      filterItems.forEach((item) => {
        if (hiddenPlannerFilters.includes(item.dataset.filter)) return;
        const option = document.createElement('option');
        option.value = item.dataset.filter;
        option.textContent = item.querySelector('.filter-label').textContent;
        taskGroupSelect.append(option);
      });
      plannerGroups.forEach((group) => {
        const option = document.createElement('option');
        option.value = group.id; option.textContent = group.name;
        taskGroupSelect.append(option);
      });
      taskGroupSelect.value = initialPreset.groupId || initialPreset.filter || '';
      label.append(taskGroupSelect);
      creatorEl.querySelector('.task-creator-controls').before(label);
    }

    const input = creatorEl.querySelector('.task-creator-input');
    if (updateTask) input.value = initialPreset.title;
    const diffBtns = creatorEl.querySelectorAll('.diff-option');
    diffBtns.forEach((btn) => {
      btn.classList.toggle('selected', btn.dataset.diff === selectedDiff);
      btn.setAttribute('aria-pressed', String(btn.dataset.diff === selectedDiff));
      btn.addEventListener('click', () => {
        diffBtns.forEach((b) => { b.classList.remove('selected'); b.setAttribute('aria-pressed', 'false'); });
        btn.classList.add('selected');
        btn.setAttribute('aria-pressed', 'true');
        selectedDiff = btn.dataset.diff;
      });
    });

    const cancelBtn = creatorEl.querySelector('.creator-btn.cancel');
    const saveBtn = creatorEl.querySelector('.creator-btn.save');
    if (updateTask) saveBtn.textContent = 'Save';

    const submitTask = () => {
      const val = input.value.trim();
      if (!val) { input.focus(); return; }
      if (updateTask) {
        if (val.length > 500 || !updateTask(val, selectedDiff)) {
          error.textContent = 'Could not save the task. Try again.';
          return;
        }
        onSave();
        return;
      }
      const selection = taskGroupSelect ? taskGroupSelect.value : initialPreset.groupId || initialPreset.filter || '';
      const filter = window.PlannerGroups.DEFAULT_FILTERS.includes(selection) ? selection : '';
      const preset = filter ? window.PlannerGroups.reminderDefaults(filter) : initialPreset;
      if (filter && window.PlannerGroups.matchesReminder({ dateStr: initialPreset.dateStr, completed: preset.completed, important: filter === 'important' }, filter)) {
        preset.dateStr = initialPreset.dateStr;
      }
      const allTasks = loadTasks();
      if (fixedGroup && !filter) {
        try { allTasks.push(window.PlannerGroups.createTemplate(val, selectedDiff, filter, filter ? '' : selection)); }
        catch (failure) { error.textContent = failure.message; return; }
      } else allTasks.push({
        id: 'task_' + Date.now() + '_' + Math.random().toString(36).slice(2, 6),
        dateStr: preset.dateStr,
        title: val,
        level: selectedDiff,
        groupId: filter ? '' : selection,
        important: filter === 'important',
        completed: filter ? preset.completed : false,
        completedOn: filter === 'completed' ? toDateString(new Date()) : undefined,
      });
      if (!saveTasks(allTasks)) {
        error.textContent = 'Could not save the task. Try again.';
        return;
      }
      onSave();
    };

    const error = document.createElement('p');
    error.className = 'planner-group-error';
    error.setAttribute('role', 'alert');
    creatorEl.append(error);
    cancelBtn.addEventListener('click', onClose);
    saveBtn.addEventListener('click', submitTask);
    input.addEventListener('keydown', (e) => {
      if (e.isComposing || e.keyCode === 229) return;
      if (e.key === 'Enter' && !e.repeat) { e.preventDefault(); submitTask(); }
    });

    creatorEl.addEventListener('keydown', (event) => {
      if (event.key === 'Escape' && !event.isComposing) { event.preventDefault(); onClose(); }
    });
    return creatorEl;
  }

  // ---- 7-Day Week Timeline: Monday through Sunday ----
  const weekListEl = document.getElementById('timeline-week-list');
  const monthLabelEl = document.getElementById('timeline-month-label');
  const currentWeekLabelEl = document.getElementById('current-week-label');
  const prevWeekBtn = document.getElementById('prev-week-btn');
  const nextWeekBtn = document.getElementById('next-week-btn');
  const todayBtn = document.getElementById('today-btn');
  const monthControls = document.getElementById('planner-month-controls');
  const monthSelect = document.getElementById('planner-month-select');
  const yearInput = document.getElementById('planner-year-input');
  const monthView = document.getElementById('planner-month-view');
  const monthGrid = document.getElementById('planner-month-grid');

  let weekOffset = 0; // 0 = current week, -1 = last week, +1 = next week
  let focusedPlannerDate = '';
  let plannerMode = store.get('plan_layout', 'timeline') === 'calendar' ? 'calendar' : 'timeline';
  let monthOffset = 0;
  let calendarStartOffset = null;
  let calendarEndOffset = null;
  let calendarJumpPending = true;
  window.PlannerWorkspace = { getSelectedWeek: () => window.WeekNavigation.describeWeek(weekOffset).monday };
  window.CadenceAgentAdapters = { ...window.CadenceAgentAdapters, tasks: {
    read() {
      const tasks = loadTasks();
      if (tasksFailed) throw Object.assign(new Error('Planner storage could not be loaded.'), { code: 'storage_error' });
      return tasks;
    },
    groups() {
      if (plannerGroupsFailed) throw Object.assign(new Error('Task groups could not be loaded.'), { code: 'storage_error' });
      return window.PlannerGroups.validateGroups(JSON.parse(localStorage.getItem('ocean_planner_groups') || '[]'));
    },
    busy: () => !!reminderCreator || !!reminderDrag || !!document.querySelector('dialog[open], .task-creator-box, .project-deadline[open]') || document.activeElement?.matches('input, textarea, select, [contenteditable="true"]'),
    write(next) {
      if (!saveTasks(next)) return false;
      renderWeekTimeline();
      return true;
    },
  } };

  function setFocusedPlannerDay(dateStr = '') {
    const previousDate = focusedPlannerDate;
    if (plannerMode === 'calendar' && dateStr) {
      const date = new Date(dateStr + 'T12:00:00');
      const now = new Date();
      monthOffset = (date.getFullYear() - now.getFullYear()) * 12 + date.getMonth() - now.getMonth();
      if (calendarStartOffset === null || monthOffset < calendarStartOffset || monthOffset > calendarEndOffset) calendarJumpPending = true;
      weekOffset = Math.round((window.WeekNavigation.describeWeek(0, date).monday - window.WeekNavigation.describeWeek(0).monday) / (7 * 24 * 60 * 60 * 1000));
    }
    focusedPlannerDate = dateStr;
    renderWeekTimeline();
    requestAnimationFrame(() => {
      if (plannerMode === 'calendar' && !dateStr) { monthSelect.focus({ preventScroll: true }); return; }
      const row = [...weekListEl.children].find((item) => item.dataset.date === (dateStr || previousDate)) || weekListEl.firstElementChild;
      if (plannerMode === 'calendar') row?.scrollIntoView({ block: 'nearest' });
      row?.querySelector('.day-meta').focus({ preventScroll: true });
    });
  }

  function isSameDate(d1, d2) {
    return (
      d1.getFullYear() === d2.getFullYear() &&
      d1.getMonth() === d2.getMonth() &&
      d1.getDate() === d2.getDate()
    );
  }

  const DAY_TITLES = ['Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday', 'Sunday'];

  function renderMonthCalendar(month, tasks) {
    const section = document.createElement('section');
    section.className = 'calendar-month';
    section.setAttribute('aria-label', month.label);
    const heading = document.createElement('h2');
    heading.textContent = month.label;
    const weekdays = document.createElement('div');
    weekdays.className = 'month-weekdays';
    weekdays.setAttribute('aria-hidden', 'true');
    weekdays.innerHTML = '<span>Mon</span><span>Tue</span><span>Wed</span><span>Thu</span><span>Fri</span><span>Sat</span><span>Sun</span>';
    const grid = document.createElement('div');
    grid.className = 'month-grid';
    grid.setAttribute('role', 'group');
    grid.setAttribute('aria-label', month.label);
    section.append(heading, weekdays, grid);
    const today = toDateString(new Date());
    month.days.forEach((date) => {
      const dateStr = toDateString(date);
      const dayTasks = window.PlannerGroups.tasksForDate(tasks, dateStr, today);
      const cell = document.createElement('button');
      cell.type = 'button';
      cell.className = 'month-day';
      cell.classList.toggle('outside-month', date.getMonth() !== month.month);
      cell.classList.toggle('is-today', dateStr === today);
      cell.classList.toggle('is-selected', dateStr === focusedPlannerDate);
      cell.disabled = date.getFullYear() < 1 || date.getFullYear() > 9999;
      cell.dataset.reminderDropDate = dateStr;
      cell.setAttribute('aria-label', date.toLocaleDateString('en-US', { weekday: 'long', month: 'long', day: 'numeric', year: 'numeric' }) + ', ' + dayTasks.length + ' tasks');
      cell.setAttribute('aria-pressed', String(dateStr === focusedPlannerDate));
      cell.setAttribute('aria-expanded', String(dateStr === focusedPlannerDate));
      if (dateStr === focusedPlannerDate) cell.setAttribute('aria-controls', 'planner-day-' + dateStr);
      const number = document.createElement('span');
      number.className = 'month-day-number';
      number.textContent = String(date.getDate());
      cell.append(number);
      dayTasks.slice(0, 2).forEach((task) => {
        const title = document.createElement('span');
        title.className = 'month-task-title' + (task.completed ? ' completed' : '');
        title.textContent = task.title;
        cell.append(title);
      });
      if (dayTasks.length > 2) {
        const more = document.createElement('span');
        more.className = 'month-more'; more.textContent = '+' + (dayTasks.length - 2) + ' more';
        cell.append(more);
      }
      cell.addEventListener('click', () => setFocusedPlannerDay(focusedPlannerDate === dateStr ? '' : dateStr));
      grid.append(cell);
    });
    return section;
  }

  function calendarMonthElement(offset) {
    const month = window.WeekNavigation.describeMonth(offset);
    const tasks = loadTasks().concat(month.mondays.flatMap((monday) => window.ProjectWorkspace?.getTasksForWeek(monday) || []));
    const section = renderMonthCalendar(month, tasks);
    section.dataset.monthOffset = String(offset);
    const planned = tasks.filter((task) => !task.isTemplate && !window.PlannerGroups.isArchived(task, toDateString(new Date())) && task.dateStr >= toDateString(month.first) && task.dateStr <= toDateString(month.last));
    section.dataset.taskCount = String(planned.length);
    section.dataset.completedCount = String(planned.filter((task) => task.completed).length);
    return section;
  }

  function syncCalendarHeader() {
    if (plannerMode !== 'calendar' || !document.querySelector('.planner-view').classList.contains('active')) return;
    const panelRect = document.querySelector('.panel').getBoundingClientRect();
    const line = (panelRect.top + panelRect.bottom) / 2;
    let visible = null;
    for (const section of monthGrid.children) {
      if (!section.classList.contains('calendar-month')) continue;
      if (!visible || section.querySelector('h2').getBoundingClientRect().top <= line) visible = section;
      else break;
    }
    if (!visible) return;
    const offset = Number(visible.dataset.monthOffset);
    if (offset === monthOffset) return;
    monthOffset = offset;
    const month = window.WeekNavigation.describeMonth(offset);
    monthLabelEl.textContent = month.label;
    if (document.activeElement !== monthSelect) monthSelect.value = String(month.month);
    if (document.activeElement !== yearInput) yearInput.value = String(month.year);
    prevWeekBtn.disabled = month.year === 1 && month.month === 0;
    nextWeekBtn.disabled = month.year === 9999 && month.month === 11;
    todayBtn.disabled = month.isCurrent;
    const count = Number(visible.dataset.taskCount);
    document.getElementById('planner-week-summary').textContent = `${count} ${count === 1 ? 'task' : 'tasks'} planned · ${visible.dataset.completedCount} completed`;
  }

  function calendarOffsetBounds() {
    const now = new Date();
    return { min: (1 - now.getFullYear()) * 12 - now.getMonth(), max: (9999 - now.getFullYear()) * 12 + 11 - now.getMonth() };
  }

  function extendCalendar(direction) {
    if (calendarStartOffset === null || plannerMode !== 'calendar') return;
    const panel = document.querySelector('.panel');
    const bounds = calendarOffsetBounds();
    if (direction > 0 && calendarEndOffset < bounds.max) {
      calendarEndOffset++;
      monthGrid.append(calendarMonthElement(calendarEndOffset));
    } else if (direction < 0 && calendarStartOffset > bounds.min) {
      const scrollTop = panel.scrollTop;
      const oldHeight = panel.scrollHeight;
      calendarStartOffset--;
      monthGrid.prepend(calendarMonthElement(calendarStartOffset));
      panel.scrollTop = scrollTop + panel.scrollHeight - oldHeight;
    }
  }

  function renderCalendarMonths() {
    if (calendarJumpPending || calendarStartOffset === null) {
      calendarStartOffset = monthOffset;
      calendarEndOffset = Math.min(monthOffset + 1, calendarOffsetBounds().max);
      calendarJumpPending = false;
    }
    monthGrid.replaceChildren();
    for (let offset = calendarStartOffset; offset <= calendarEndOffset; offset++) monthGrid.append(calendarMonthElement(offset));
  }

  function renderWeekTimeline() {
    if (!weekListEl) return;
    const week = window.WeekNavigation.describeWeek(weekOffset);
    const monday = week.monday;
    const now = new Date();
    const tomorrow = new Date();
    tomorrow.setDate(now.getDate() + 1);
    const isMonth = plannerMode === 'calendar';
    const month = window.WeekNavigation.describeMonth(monthOffset);
    document.querySelector('.planner-view').classList.toggle('is-month-view', isMonth);
    monthControls.hidden = !isMonth;
    monthView.hidden = !isMonth;
    monthView.after(weekListEl);
    currentWeekLabelEl.hidden = isMonth;
    monthSelect.value = String(month.month);
    yearInput.value = String(month.year);
    prevWeekBtn.disabled = isMonth && month.year === 1 && month.month === 0;
    nextWeekBtn.disabled = isMonth && month.year === 9999 && month.month === 11;
    prevWeekBtn.title = isMonth ? 'Previous month' : 'Previous week';
    nextWeekBtn.title = isMonth ? 'Next month' : 'Next week';
    prevWeekBtn.setAttribute('aria-label', prevWeekBtn.title);
    nextWeekBtn.setAttribute('aria-label', nextWeekBtn.title);
    document.querySelectorAll('.mode-pill').forEach((pill) => {
      const active = pill.dataset.mode === plannerMode;
      pill.classList.toggle('active', active);
      pill.setAttribute('aria-pressed', String(active));
    });

    const midWeek = new Date(monday);
    midWeek.setDate(monday.getDate() + 3);
    const monthLong = midWeek.toLocaleString('en-US', { month: 'long' });

    if (monthLabelEl) {
      monthLabelEl.textContent = isMonth ? month.label : `${monthLong} ${midWeek.getFullYear()}`;
    }
    if (currentWeekLabelEl) {
      document.getElementById('current-week-name').textContent = week.label;
      document.getElementById('current-week-range').textContent = week.range;
      currentWeekLabelEl.classList.toggle('is-current', week.isCurrent);
      currentWeekLabelEl.setAttribute('aria-label', week.accessibleLabel);
    }
    if (todayBtn) todayBtn.disabled = isMonth ? month.isCurrent : week.isCurrent;

    const projectTasks = isMonth ? month.mondays.flatMap((start) => window.ProjectWorkspace?.getTasksForWeek(start) || []) : window.ProjectWorkspace?.getTasksForWeek(monday) || [];
    if (isMonth && focusedPlannerDate && !month.mondays.some((start) => toDateString(start) === toDateString(monday))) {
      projectTasks.push(...(window.ProjectWorkspace?.getTasksForWeek(monday) || []));
    }
    const allTasks = loadTasks().concat(projectTasks);
    const weekTasks = allTasks.filter((task) => !task.isTemplate && !window.PlannerGroups.isArchived(task, toDateString(now)) && task.dateStr >= toDateString(isMonth ? month.first : monday) && task.dateStr <= toDateString(isMonth ? month.last : week.sunday));
    document.getElementById('planner-week-summary').textContent = `${weekTasks.length} ${weekTasks.length === 1 ? 'task' : 'tasks'} planned · ${weekTasks.filter((task) => task.completed).length} completed`;
    if (focusedPlannerDate < toDateString(monday) || focusedPlannerDate > toDateString(week.sunday)) focusedPlannerDate = '';
    weekListEl.classList.toggle('has-focused-day', !!focusedPlannerDate);
    document.getElementById('planner-focus-today').hidden = !!focusedPlannerDate || isMonth;
    document.getElementById('planner-show-all').hidden = !focusedPlannerDate;
    document.getElementById('planner-focus-label').textContent = focusedPlannerDate ?
      new Date(focusedPlannerDate + 'T12:00:00').toLocaleDateString('en-US', { weekday: 'long', month: 'short', day: 'numeric' }) : '';
    document.getElementById('planner-show-all').textContent = 'Close details';
    weekListEl.hidden = isMonth && !focusedPlannerDate;
    if (isMonth) renderCalendarMonths();
    weekListEl.innerHTML = '';

    for (let i = 0; i < 7; i++) {
      const date = new Date(monday);
      date.setDate(monday.getDate() + i);
      const dateStr = toDateString(date);

      const isToday = isSameDate(date, now);
      const isTomorrow = isSameDate(date, tomorrow);

      let titleLabel = DAY_TITLES[i];
      if (isToday) titleLabel = 'Today';
      else if (isTomorrow) titleLabel = 'Tomorrow';

      const dayTasks = window.PlannerGroups.tasksForDate(allTasks, dateStr, toDateString(now));
      const reminderCountText = `${dayTasks.length} ${dayTasks.length === 1 ? 'task' : 'tasks'}`;

      const row = document.createElement('div');
      row.className = `timeline-day-row ${isToday ? 'today-row' : ''}`;
      row.classList.toggle('is-empty', dayTasks.length === 0);
      row.classList.toggle('is-focused', focusedPlannerDate === dateStr);
      row.setAttribute('role', 'listitem');
      row.dataset.date = dateStr;
      row.dataset.reminderDropDate = dateStr;
      row.tabIndex = 0;
      row.setAttribute('aria-label', titleLabel + ', ' + dateStr);
      const toggleDay = () => setFocusedPlannerDay(focusedPlannerDate === dateStr ? '' : dateStr);
      row.addEventListener('click', (event) => {
        if (!event.target.closest('button, input, textarea, select, summary, a, .task-card, .task-creator-box')) toggleDay();
      });
      row.addEventListener('keydown', (event) => {
        if (event.target === row && ['Enter', ' '].includes(event.key) && !event.repeat) {
          event.preventDefault(); toggleDay();
        }
      });

      const dayMonthName = date.toLocaleString('en-US', { month: 'short' });

      // Render Day Meta
      const metaEl = document.createElement('button');
      metaEl.type = 'button';
      metaEl.className = 'day-meta day-focus-toggle';
      metaEl.setAttribute('aria-label', 'Focus ' + DAY_TITLES[i] + ', ' + dateStr);
      metaEl.setAttribute('aria-expanded', String(focusedPlannerDate === dateStr));
      metaEl.setAttribute('aria-controls', 'planner-day-' + dateStr);
      metaEl.addEventListener('click', toggleDay);
      metaEl.innerHTML = `
        <span class="day-title ${isToday ? 'is-today' : ''}">${titleLabel}</span>
        <span class="day-number">${date.getDate()}</span>
        <span class="day-sub">${dayMonthName}</span>
        <span class="day-reminders-count">${reminderCountText}</span>
      `;
      row.appendChild(metaEl);

      // Render Day Content (Tasks + Add Task flow)
      const contentEl = document.createElement('div');
      contentEl.className = 'day-content';
      contentEl.id = 'planner-day-' + dateStr;
      contentEl.hidden = focusedPlannerDate !== dateStr;

      // 1. Task Items List
      const taskListEl = document.createElement('div');
      taskListEl.className = 'task-items-list';

      if (dayTasks.length === 0) {
        const emptyMsg = document.createElement('div');
        emptyMsg.className = 'empty-day-text';
        emptyMsg.textContent = 'Drop a task here';
        taskListEl.appendChild(emptyMsg);
      } else {
        dayTasks.forEach((task) => {
          const card = document.createElement('div');
          card.className = `task-card ${task.completed ? 'completed' : ''}`;
          card.innerHTML = `
            <button class="task-checkbox" aria-label="Toggle completed" title="Mark as ${task.completed ? 'incomplete' : 'complete'}">
              <svg viewBox="0 0 24 24"><path d="M4 12l5 5L20 7"/></svg>
            </button>
            <span class="task-title">${escapeHtml(task.title)}${task.projectId ? `<span class="task-project-label">${escapeHtml(task.projectTitle)}</span>` : ''}</span>
            ${renderLevelBadge(task.level)}
            <button class="task-delete-btn" aria-label="Delete task">
              <svg viewBox="0 0 24 24"><path d="M18 6L6 18M6 6l12 12"/></svg>
            </button>
          `;

          // Event: Toggle complete
          const chk = card.querySelector('.task-checkbox');
          chk.addEventListener('click', () => {
            if (task.projectId) {
              if (!window.ProjectWorkspace.setTaskCompleted(task.projectId, task.projectTaskId, !task.completed)) {
                plannerGroupError.textContent = 'Could not save the project task. Try again.';
              }
              return;
            }
            const currentTasks = loadTasks();
            const currentTask = currentTasks.find((item) => item.id === task.id);
            if (!currentTask) return;
            Object.assign(currentTask, window.PlannerGroups.setCompleted(currentTask, !currentTask.completed));
            if (!saveTasks(currentTasks)) { plannerGroupError.textContent = 'Could not save the task. Try again.'; return; }
            renderWeekTimeline();
          });

          // Event: Delete task
          const del = card.querySelector('.task-delete-btn');
          if (task.projectId) {
            del.setAttribute('aria-label', 'Unassign project task from ' + DAY_TITLES[task.projectDay]);
          }
          del.addEventListener('click', () => {
            if (task.projectId) {
              if (!window.ProjectWorkspace.unassignDay(task.projectId, task.projectTaskId, task.projectDay, dateStr)) {
                plannerGroupError.textContent = 'Could not save the project schedule. Try again.';
              }
              return;
            }
            const currentTasks = loadTasks();
            const index = currentTasks.findIndex((t) => t.id === task.id);
            if (index !== -1) {
              currentTasks.splice(index, 1);
              if (!saveTasks(currentTasks)) { plannerGroupError.textContent = 'Could not save the task. Try again.'; return; }
              renderWeekTimeline();
            }
          });

          taskListEl.appendChild(card);
        });
      }
      contentEl.appendChild(taskListEl);

      // 2. Add Task Trigger & Inline Creator
      const actionsEl = document.createElement('div');
      actionsEl.className = 'day-actions';

      const addBtn = document.createElement('button');
      addBtn.className = 'add-task-trigger';
      addBtn.innerHTML = `
        <svg viewBox="0 0 24 24"><path d="M12 5v14M5 12h14"/></svg>
        <span>Add task</span>
      `;

      let creatorEl = null;

      addBtn.addEventListener('click', () => {
        if (creatorEl) return;
        addBtn.style.display = 'none';

        const closeCreator = () => {
          creatorEl.remove();
          creatorEl = null;
          addBtn.style.display = 'inline-flex';
          addBtn.focus();
        };
        const dateFilter = dateStr < toDateString(now) ? 'overdue' : dateStr > toDateString(now) ? 'upcoming' : 'today';
        creatorEl = createTaskCreator({ dateStr, level: 'medium', groupId: selectedPlannerGroup, filter: dateFilter }, closeCreator, renderWeekTimeline);
        contentEl.appendChild(creatorEl);
        creatorEl.querySelector('input').focus();
      });

      actionsEl.appendChild(addBtn);
      contentEl.appendChild(actionsEl);

      row.appendChild(contentEl);
      weekListEl.appendChild(row);
    }
    if (isMonth && focusedPlannerDate) {
      const date = new Date(focusedPlannerDate + 'T12:00:00');
      const detailMonthOffset = (date.getFullYear() - now.getFullYear()) * 12 + date.getMonth() - now.getMonth();
      const grid = monthGrid.querySelector('[data-month-offset="' + detailMonthOffset + '"]')?.querySelector('.month-grid');
      if (grid) {
        const cells = [...grid.children];
        const selectedIndex = cells.findIndex((cell) => cell.dataset.reminderDropDate === focusedPlannerDate);
        if (selectedIndex >= 0) cells[Math.min(cells.length - 1, selectedIndex - selectedIndex % 7 + 6)].after(weekListEl);
      }
    }
  }

  function escapeHtml(str) {
    return str
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;')
      .replace(/'/g, '&#039;');
  }

  if (prevWeekBtn) {
    prevWeekBtn.addEventListener('click', () => {
      if (plannerMode === 'calendar') { monthOffset--; focusedPlannerDate = ''; calendarJumpPending = true; }
      else weekOffset--;
      renderWeekTimeline();
    });
  }
  if (nextWeekBtn) {
    nextWeekBtn.addEventListener('click', () => {
      if (plannerMode === 'calendar') { monthOffset++; focusedPlannerDate = ''; calendarJumpPending = true; }
      else weekOffset++;
      renderWeekTimeline();
    });
  }
  if (todayBtn) {
    todayBtn.addEventListener('click', () => {
      weekOffset = 0;
      monthOffset = 0;
      calendarJumpPending = true;
      focusedPlannerDate = '';
      renderWeekTimeline();
    });
  }

  document.getElementById('planner-focus-today').addEventListener('click', () => {
    weekOffset = 0;
    setFocusedPlannerDay(toDateString(new Date()));
  });
  document.getElementById('planner-show-all').addEventListener('click', () => setFocusedPlannerDay());
  function setPlannerMode(mode) {
    plannerMode = mode === 'calendar' ? 'calendar' : 'timeline';
    focusedPlannerDate = '';
    calendarJumpPending = true;
    store.set('plan_layout', plannerMode);
    renderWeekTimeline();
    document.querySelector('.panel').scrollTop = 0;
  }
  document.querySelectorAll('.mode-pill').forEach((pill) => pill.addEventListener('click', () => setPlannerMode(pill.dataset.mode)));
  Array.from({ length: 12 }, (_, month) => {
    const option = document.createElement('option');
    option.value = String(month);
    option.textContent = new Date(2026, month, 1).toLocaleDateString('en-US', { month: 'long' });
    monthSelect.append(option);
  });
  function selectCalendarMonth() {
    const year = Number(yearInput.value);
    if (!Number.isInteger(year) || year < 1 || year > 9999) {
      yearInput.setCustomValidity('Choose a year from 1 to 9999.');
      yearInput.reportValidity();
      return;
    }
    yearInput.setCustomValidity('');
    const now = new Date();
    monthOffset = (year - now.getFullYear()) * 12 + Number(monthSelect.value) - now.getMonth();
    calendarJumpPending = true;
    focusedPlannerDate = '';
    renderWeekTimeline();
    document.querySelector('.panel').scrollTop = 0;
  }
  monthSelect.addEventListener('change', selectCalendarMonth);
  yearInput.addEventListener('change', selectCalendarMonth);
  yearInput.addEventListener('input', () => yearInput.setCustomValidity(''));
  const plannerPanel = document.querySelector('.panel');
  function extendVisibleCalendar(direction) {
    if (plannerMode !== 'calendar' || !document.querySelector('.planner-view').classList.contains('active')) return;
    const panelRect = plannerPanel.getBoundingClientRect();
    const first = monthGrid.querySelector('[data-month-offset="' + calendarStartOffset + '"]');
    const last = monthGrid.querySelector('[data-month-offset="' + calendarEndOffset + '"]');
    if (direction > 0 && last && last.getBoundingClientRect().bottom < panelRect.bottom + 250) extendCalendar(1);
    if (direction < 0 && first && first.getBoundingClientRect().top > panelRect.top - 180) extendCalendar(-1);
  }
  plannerPanel.addEventListener('wheel', (event) => extendVisibleCalendar(event.deltaY), { passive: true });
  let lastPlannerScrollTop = plannerPanel.scrollTop;
  plannerPanel.addEventListener('scroll', () => {
    const direction = plannerPanel.scrollTop - lastPlannerScrollTop;
    lastPlannerScrollTop = plannerPanel.scrollTop;
    // Prepend on wheel input so programmatic jumps can still reach the header.
    if (direction > 0) extendVisibleCalendar(1);
    syncCalendarHeader();
  }, { passive: true });

  document.addEventListener('project-plan-changed', () => {
    updateCategoryCounts();
    renderWeekTimeline();
  });
  initializePlannerStatusControls();
  renderPlannerGroups();
  renderWeekTimeline();
  updateCategoryCounts();
  tickClock();
})();

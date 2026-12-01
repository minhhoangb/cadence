((root) => {
  'use strict';
  const COLORS = [
    { value: '#9f9a90', name: 'Gray' }, { value: '#c0a67f', name: 'Sand' },
    { value: '#b7866c', name: 'Terracotta' }, { value: '#ba8086', name: 'Rose' },
    { value: '#a18ba5', name: 'Purple' }, { value: '#8fa786', name: 'Green' },
    { value: '#a4aa7a', name: 'Olive' }, { value: '#86a69d', name: 'Jade' },
  ];
  const DEFAULT_COLOR = COLORS[0].value;
  const DEFAULT_FILTERS = ['overdue', 'today', 'important', 'upcoming', 'completed'];
  function validateHiddenFilters(value) {
    if (!Array.isArray(value) || value.length > DEFAULT_FILTERS.length ||
        !value.every((key) => DEFAULT_FILTERS.includes(key))) throw new Error('Invalid status list.');
    return [...new Set(value)];
  }
  function setGroupColor(groups, groupId, color) {
    if (!groups.some((group) => group.id === groupId)) throw new Error('Group not found.');
    return validateGroups(groups.map((group) => group.id === groupId ? { ...group, color } : group));
  }
  const normalized = (name) => name.normalize('NFD').replace(/\p{M}/gu, '').replace(/[đĐ]/g, 'd').toLowerCase().trim();
  function validateGroups(value) {
    if (!Array.isArray(value) || value.length > 30) throw new Error('You can have up to 30 task groups.');
    const ids = new Set();
    const names = new Set();
    return value.map((group) => {
      if (!group || typeof group.id !== 'string' || !group.id || ids.has(group.id) ||
          typeof group.name !== 'string' || !group.name.trim() || group.name.length > 60 ||
          names.has(normalized(group.name))) throw new Error('Group names must have 1 to 60 characters and be unique.');
      ids.add(group.id); names.add(normalized(group.name));
      const color = group.color === undefined ? DEFAULT_COLOR : group.color;
      if (typeof color !== 'string' || !/^#[0-9a-f]{6}$/i.test(color)) throw new Error('Invalid group color.');
      return { id: group.id, name: group.name.trim(), color: color.toLowerCase() };
    });
  }
  function addGroup(groups, name, color = DEFAULT_COLOR) {
    return validateGroups([...groups, { id: crypto.randomUUID(), name, color }]);
  }
  const matchesGroup = (task, groupId) => !groupId || task.groupId === groupId || task.groupIds?.includes(groupId) === true;
  function renameGroup(groups, groupId, name) {
    if (!groups.some((group) => group.id === groupId)) throw new Error('Group not found.');
    return validateGroups(groups.map((group) => group.id === groupId ? { ...group, name } : group));
  }
  function removeGroup(groups, groupId) {
    if (!groups.some((group) => group.id === groupId)) throw new Error('Group not found.');
    return validateGroups(groups.filter((group) => group.id !== groupId));
  }
  function reminderDefaults(filter, reference = new Date()) {
    const date = new Date(reference);
    if (filter === 'overdue') date.setDate(date.getDate() - 1);
    else if (filter === 'upcoming') date.setDate(date.getDate() + 1);
    const dateStr = date.getFullYear() + '-' + String(date.getMonth() + 1).padStart(2, '0') + '-' + String(date.getDate()).padStart(2, '0');
    return { dateStr, level: filter === 'important' ? 'hard' : 'medium', completed: filter === 'completed' };
  }
  const completionDay = (task) => task.completedOn || task.dateStr || '';
  const isArchived = (task, today = reminderDefaults('today').dateStr) =>
    !!task.archiveDeletedBy || !task.isTemplate && !task.projectId && task.completed === true && !!completionDay(task) && completionDay(task) < today;
  function setCompleted(task, completed, today = reminderDefaults('today').dateStr) {
    return { ...task, completed, completedOn: completed ? today : undefined,
      excludedReminderFilters: (task.excludedReminderFilters || []).filter((filter) => filter !== 'completed') };
  }
  function normalizeTasks(tasks, today = reminderDefaults('today').dateStr) {
    if (!Array.isArray(tasks) || tasks.some((task) => !task || typeof task.id !== 'string' || typeof task.title !== 'string')) {
      throw new Error('Could not load tasks. Your saved data is preserved.');
    }
    return tasks.map((task) => {
      const filter = task.isTemplate && task.reminderFilters?.find((value) => value !== 'important' && DEFAULT_FILTERS.includes(value));
      if (filter) {
        const preset = reminderDefaults(filter, new Date(today + 'T12:00:00'));
        task = { ...task, isTemplate: false, dateStr: task.dateStr || preset.dateStr,
          completed: task.completed || preset.completed,
          important: task.important === true || task.reminderFilters.includes('important') };
      }
      if (task.completed && !task.isTemplate && !task.completedOn) return { ...task, completedOn: task.dateStr || today };
      return task;
    });
  }
  function matchesReminder(task, filter, today = reminderDefaults('today').dateStr) {
    if (isArchived(task, today)) return false;
    if (!filter) return true;
    if (filter === 'completed') return !!task.completed;
    if (task.completed) return false;
    if (filter === 'overdue') return task.dateStr < today;
    if (filter === 'today') return task.dateStr === today;
    if (filter === 'upcoming') return task.dateStr > today;
    if (filter === 'important') return task.important === true || task.level === 'hard' || task.reminderFilters?.includes('important') === true;
    return true;
  }
  function matchesLibrary(task, filter = '', groupId = '', today = reminderDefaults('today').dateStr) {
    if (isArchived(task, today)) return false;
    if (groupId) return matchesGroup(task, groupId);
    if (task.excludedReminderFilters?.includes(filter)) return false;
    if (task.isTemplate) return filter === 'important' && task.reminderFilters?.includes('important') === true;
    return matchesReminder(task, filter, today);
  }
  function libraryTasks(tasks, filter = '', groupId = '', today = reminderDefaults('today').dateStr) {
    const entries = [];
    const projectTasks = new Map();
    tasks.forEach((task) => {
      if (!matchesLibrary(task, filter, groupId, today)) return;
      if (!task.projectId || !task.projectTaskId) { entries.push(task); return; }
      // Filter dates first so each status lists only its matching weekdays.
      const key = JSON.stringify([task.projectId, task.projectTaskId]);
      const entry = projectTasks.get(key);
      if (entry) {
        if (!entry.reminderDates.includes(task.dateStr)) entry.reminderDates.push(task.dateStr);
      } else {
        const reminder = { ...task, reminderDates: [task.dateStr] };
        projectTasks.set(key, reminder);
        entries.push(reminder);
      }
    });
    return entries;
  }
  function createTemplate(title, level, filter = '', groupId = '') {
    if (typeof title !== 'string' || !title.trim() || title.trim().length > 500 ||
        !['easy', 'medium', 'hard'].includes(level) || (filter && !DEFAULT_FILTERS.includes(filter))) {
      throw new Error('Invalid task.');
    }
    return { id: 'task_' + crypto.randomUUID(), title: title.trim(), level, isTemplate: true,
      groupId, groupIds: groupId ? [groupId] : [], reminderFilters: filter ? [filter] : [], completed: false };
  }
  function scheduleTask(task, dateStr) {
    if (!task || typeof task.id !== 'string' ||
        typeof dateStr !== 'string' || !/^\d{4}-\d{2}-\d{2}$/.test(dateStr)) throw new Error('Could not schedule the task.');
    const date = new Date(dateStr + 'T00:00:00Z');
    if (!Number.isFinite(date.getTime()) || date.toISOString().slice(0, 10) !== dateStr) throw new Error('Invalid date.');
    if (!task.isTemplate) return { ...setCompleted(task, false), dateStr, excludedReminderFilters: [] };
    return { id: 'task_' + crypto.randomUUID(), sourceTaskId: task.id, title: task.title, level: task.level,
      dateStr, groupId: task.groupId || '', groupIds: [...(task.groupIds || [])],
      important: task.important === true || task.reminderFilters?.includes('important') === true, completed: false };
  }
  function copyToGroup(task, filter = '', groupId = '', reference = new Date()) {
    if (!task || (!groupId && !DEFAULT_FILTERS.includes(filter))) throw new Error('Invalid group.');
    if (groupId) return { ...task, groupIds: [...new Set([task.groupId, ...(task.groupIds || []), groupId].filter(Boolean))] };
    const excludedReminderFilters = (task.excludedReminderFilters || []).filter((value) => value !== filter);
    if (filter === 'important') return { ...task, important: true,
      reminderFilters: [...new Set([...(task.reminderFilters || []), filter])], excludedReminderFilters };
    const preset = reminderDefaults(filter, reference);
    const dateStr = filter === 'completed' ? task.dateStr || preset.dateStr : preset.dateStr;
    return { ...setCompleted(task, filter === 'completed', reminderDefaults('today', reference).dateStr),
      isTemplate: false, dateStr, excludedReminderFilters };
  }
  function removeFromGroup(task, filter = '', groupId = '') {
    if (!task || (!groupId && !DEFAULT_FILTERS.includes(filter))) throw new Error('Invalid group.');
    if (groupId) return { ...task, groupId: task.groupId === groupId ? '' : (task.groupId || ''),
      groupIds: (task.groupIds || []).filter((value) => value !== groupId) };
    // Remember manual removals from statuses inferred from a task's date or priority.
    return { ...task, reminderFilters: (task.reminderFilters || []).filter((value) => value !== filter),
      excludedReminderFilters: [...new Set([...(task.excludedReminderFilters || []), filter])] };
  }
  const tasksForDate = (tasks, dateStr, today) => tasks.filter((task) => !task.isTemplate && !isArchived(task, today) && task.dateStr === dateStr);
  function archiveWeeks(tasks, today = reminderDefaults('today').dateStr, history = []) {
    const dateString = (date) => String(date.getFullYear()).padStart(4, '0') + '-' + String(date.getMonth() + 1).padStart(2, '0') + '-' + String(date.getDate()).padStart(2, '0');
    const currentMonday = new Date(today + 'T12:00:00');
    currentMonday.setDate(currentMonday.getDate() - (currentMonday.getDay() + 6) % 7);
    const currentStart = dateString(currentMonday);
    const weeks = new Map();
    const collect = (task, saved = false) => {
      if (task.archiveDeletedBy || task.isTemplate || !task.title.trim()) return;
      const day = task.dateStr || (task.completed ? completionDay(task) : '');
      if (typeof day !== 'string' || !/^\d{4}-\d{2}-\d{2}$/.test(day)) return;
      const date = new Date(day + 'T12:00:00');
      if (!Number.isFinite(date.getTime()) || dateString(date) !== day) return;
      date.setDate(date.getDate() - (date.getDay() + 6) % 7);
      const startDate = dateString(date);
      // Past plans retain Project occurrences after a weekly schedule is edited or removed.
      if (saved && startDate >= currentStart) return;
      if (!weeks.has(startDate)) {
        const days = Array.from({ length: 7 }, (_, index) => {
          const value = new Date(date); value.setDate(value.getDate() + index);
          return { dateStr: dateString(value), tasks: [] };
        });
        weeks.set(startDate, { startDate, endDate: days[6].dateStr, year: startDate.slice(0, 4), days, tasks: new Map() });
      }
      weeks.get(startDate).tasks.set(task.id, { ...task, dateStr: day });
    };
    history.forEach((task) => collect(task, true));
    tasks.forEach((task) => collect(task));
    return [...weeks.values()].map(({ tasks: planned, ...week }) => {
      planned.forEach((task) => week.days.find((day) => day.dateStr === task.dateStr).tasks.push(task));
      const count = [...planned.values()].filter((task) => task.completed).length;
      const total = planned.size;
      return { ...week, count, total, percentage: Math.round(count / total * 100),
        state: week.startDate === currentStart ? 'current' : week.startDate < currentStart ? 'past' : 'upcoming' };
    }).sort((a, b) => b.startDate.localeCompare(a.startDate));
  }
  const model = { completionDay, isArchived, setCompleted, normalizeTasks, archiveWeeks, createTemplate, scheduleTask, copyToGroup, removeFromGroup, matchesLibrary, libraryTasks, tasksForDate, reminderDefaults, matchesReminder, COLORS, DEFAULT_COLOR, DEFAULT_FILTERS, validateHiddenFilters, setGroupColor, validateGroups, addGroup, matchesGroup, renameGroup, removeGroup };
  if (typeof module !== 'undefined' && module.exports) module.exports = model;
  else root.PlannerGroups = model;
})(typeof window === 'undefined' ? globalThis : window);

/* Project checklists also supply their assigned weekdays to Planner. */
((root) => {
  'use strict';
  const DAYS = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'];
  const id = () => crypto.randomUUID();
  const newProject = (title) => ({ id: id(), title, dueDate: '', assignFrom: '', tasks: [] });
  // Add task creates an empty checkbox row ready for typing.
  const newTask = (title) => ({ id: id(), title, level: 'medium', completed: false, days: [] });
  const dateString = (date) => String(date.getFullYear()).padStart(4, '0') + '-' + String(date.getMonth() + 1).padStart(2, '0') + '-' + String(date.getDate()).padStart(2, '0');
  const validDate = (date) => date === '' || (typeof date === 'string' &&
    /^\d{4}-\d{2}-\d{2}$/.test(date) && Number.isFinite(Date.parse(date)) && new Date(date).toISOString().slice(0, 10) === date);
  function weekStart(reference = new Date()) {
    const date = new Date(reference);
    date.setDate(date.getDate() - (date.getDay() + 6) % 7);
    return dateString(date);
  }
  function assignedDays(task, monday) {
    const key = weekStart(monday);
    if (task.excludedWeeks?.includes(key)) return [];
    return task.weekDays ? task.weekDays[key] || [] : key === weekStart() ? task.days : [];
  }

  function validateProjects(value, reference = new Date()) {
    const validTitle = (title) => typeof title === 'string' && title.trim().length > 0 && title.length <= 500;
    if (!Array.isArray(value) || value.length > 100) throw new Error('A plan can contain up to 100 projects.');
    return value.map((project) => {
      if (!project || !validTitle(project.title) || !validDate(project.dueDate) ||
          !Array.isArray(project.tasks) || project.tasks.length > 500) {
        throw new Error('Each project needs a title, a valid due date and up to 500 tasks.');
      }
      const assignFrom = project.assignFrom === undefined ? '' : project.assignFrom;
      if (!validDate(assignFrom) || (assignFrom && (!project.dueDate || assignFrom > project.dueDate))) {
        throw new Error('Choose valid assignment dates, with the end date on or after the start date.');
      }
      return {
        id: typeof project.id === 'string' ? project.id : id(),
        title: project.title.trim(),
        dueDate: project.dueDate,
        assignFrom,
        tasks: project.tasks.map((task) => {
          if (!task || typeof task.title !== 'string' || task.title.length > 500 || typeof task.completed !== 'boolean' ||
              !Array.isArray(task.days) || task.days.length > 7 ||
              !task.days.every((day) => Number.isInteger(day) && day >= 0 && day <= 6)) {
            throw new Error('Task titles must be text; completion state and weekdays must be valid.');
          }
          if (task.excludedWeeks !== undefined && (!Array.isArray(task.excludedWeeks) || !task.excludedWeeks.every((week) => typeof week === 'string' && week !== '' && validDate(week) && new Date(week + 'T12:00:00').getDay() === 1))) {
            throw new Error('Excluded weeks must be valid Mondays.');
          }
          if (task.level !== undefined && !['easy', 'medium', 'hard'].includes(task.level)) {
            throw new Error('Task difficulty must be Easy, Medium or Hard.');
          }
          const weekDays = task.weekDays === undefined ? (task.days.length ? { [weekStart(reference)]: task.days } : {}) : task.weekDays;
          if (!weekDays || typeof weekDays !== 'object' || Array.isArray(weekDays) ||
              !Object.entries(weekDays).every(([week, days]) => week !== '' && validDate(week) && new Date(week + 'T12:00:00').getDay() === 1 &&
                Array.isArray(days) && days.length <= 7 && days.every((day) => Number.isInteger(day) && day >= 0 && day <= 6))) {
            throw new Error('Assigned weeks must be valid Mondays with valid weekdays.');
          }
          return {
            id: typeof task.id === 'string' ? task.id : id(),
            title: task.title.trim(), level: task.level ?? 'medium', completed: task.completed,
            days: [...new Set(task.days)].sort((a, b) => a - b),
            weekDays: Object.fromEntries(Object.entries(weekDays).map(([week, days]) => [week, [...new Set(days)].sort((a, b) => a - b)])),
            ...(task.excludedWeeks ? { excludedWeeks: [...new Set(task.excludedWeeks)].sort() } : {}),
          };
        }),
      };
    });
  }

  function assignDateRange(project, from, to) {
    if (!from || !to || !validDate(from) || !validDate(to) || from > to) {
      throw new Error('Choose valid dates, with To day on or after Assign from day.');
    }
    const normalized = validateProjects([project])[0];
    const end = new Date(to + 'T12:00:00');
    const tasks = normalized.tasks.map((task) => {
      const weekDays = {};
      Object.entries(task.weekDays).forEach(([week, days]) => {
        const kept = days.filter((day) => {
          const date = new Date(week + 'T12:00:00');
          date.setDate(date.getDate() + day);
          const key = dateString(date);
          return !normalized.assignFrom || key < normalized.assignFrom || key > normalized.dueDate;
        });
        if (kept.length) weekDays[week] = kept;
      });
      const assignedWeeks = new Set();
      for (const date = new Date(from + 'T12:00:00'); date <= end; date.setDate(date.getDate() + 1)) {
        const day = (date.getDay() + 6) % 7;
        if (!task.days.includes(day)) continue;
        const week = weekStart(date);
        weekDays[week] = [...new Set([...(weekDays[week] || []), day])].sort((a, b) => a - b);
        assignedWeeks.add(week);
      }
      return { ...task, weekDays,
        ...(task.excludedWeeks ? { excludedWeeks: task.excludedWeeks.filter((week) => !assignedWeeks.has(week)) } : {}) };
    });
    return { ...normalized, assignFrom: from, dueDate: to, tasks };
  }

  function importPlan(text, reference = new Date()) {
    if (text.length > 1024 * 1024) throw new Error('This plan is too large (maximum 1 MB).');
    let plan;
    try { plan = JSON.parse(text); } catch { throw new Error('Paste a plan created with Copy plan.'); }
    if (!plan || plan.format !== 'ocean-project-plan' || plan.version !== 1) {
      throw new Error('Paste a plan created with Copy plan.');
    }
    return validateProjects(plan.projects, reference).map((project) => ({
      ...project, id: id(), tasks: project.tasks.map((task) => ({ ...task, id: id() })),
    }));
  }

  function plannerTasks(projects, monday) {
    return projects.flatMap((project) => project.tasks.filter((task) => task.title.trim()).flatMap((task) => assignedDays(task, monday).map((day) => {
      const date = new Date(monday);
      date.setDate(date.getDate() + day);
      const dateStr = dateString(date);
      return { id: 'project_' + project.id + '_' + task.id + '_' + dateStr, title: task.title,
        level: task.level ?? 'medium', completed: task.completed, dateStr, projectId: project.id,
        projectTaskId: task.id, projectTitle: project.title, projectDay: day };
    })));
  }

  function allPlannerTasks(projects) {
    const normalized = validateProjects(projects);
    const weeks = new Set(normalized.flatMap((project) => project.tasks.flatMap((task) => Object.keys(task.weekDays))));
    return [...weeks].sort().flatMap((week) => plannerTasks(normalized, new Date(week + 'T12:00:00')));
  }

  const model = { DAYS, newProject, newTask, validateProjects, importPlan, plannerTasks, allPlannerTasks, weekStart, assignedDays, assignDateRange };
  if (typeof module !== 'undefined' && module.exports) module.exports = model;
  else root.ProjectPlan = model;
})(typeof window === 'undefined' ? globalThis : window);

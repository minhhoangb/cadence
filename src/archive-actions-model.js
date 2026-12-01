((root) => {
  'use strict';
  function validateHiddenWeeks(value) {
    if (!Array.isArray(value) || !value.every((day) => typeof day === 'string' && /^\d{4}-\d{2}-\d{2}$/.test(day) &&
        Number.isFinite(Date.parse(day)) && new Date(day).toISOString().slice(0, 10) === day && new Date(day + 'T12:00:00').getDay() === 1)) {
      throw new Error('Could not read hidden weeks. Saved data has not been changed.');
    }
    return [...new Set(value)];
  }
  function validateUndo(value) {
    if (value === null) return null;
    if (!value || typeof value.actionId !== 'string' || !value.actionId || !Array.isArray(value.projectTasks) ||
        !value.projectTasks.every((pair) => Array.isArray(pair) && pair.length === 2 && pair.every((id) => typeof id === 'string' && id))) {
      throw new Error('Could not read the last week deletion.');
    }
    validateHiddenWeeks([value.startDate]);
    return { actionId: value.actionId, startDate: value.startDate, projectTasks: value.projectTasks };
  }
  function removeWeek(data, week) {
    const actionId = crypto.randomUUID();
    const inWeek = (task) => !task.isTemplate && !task.archiveDeletedBy &&
      (task.dateStr || task.completedOn || '') >= week.startDate && (task.dateStr || task.completedOn || '') <= week.endDate;
    const remove = (task) => inWeek(task) ? { ...task, archiveDeletedBy: actionId } : task;
    const references = new Set(week.days.flatMap((day) => day.tasks).filter((task) => task.projectId)
      .map((task) => JSON.stringify([task.projectId, task.projectTaskId])));
    const projectTasks = [];
    const projects = data.projects.map((project) => ({ ...project, tasks: project.tasks.map((task) => {
      if (!references.has(JSON.stringify([project.id, task.id])) || task.excludedWeeks?.includes(week.startDate)) return task;
      projectTasks.push([project.id, task.id]);
      return { ...task, excludedWeeks: [...(task.excludedWeeks || []), week.startDate].sort() };
    }) }));
    return { tasks: data.tasks.map(remove), history: data.history.map(remove), projects,
      undo: { actionId, startDate: week.startDate, projectTasks } };
  }
  function restoreWeek(data, undo) {
    const restore = (task) => {
      if (task.archiveDeletedBy !== undo.actionId) return task;
      const { archiveDeletedBy, ...rest } = task;
      return rest;
    };
    return { tasks: data.tasks.map(restore), history: data.history.map(restore),
      projects: data.projects.map((project) => ({ ...project, tasks: project.tasks.map((task) =>
        undo.projectTasks.some(([projectId, taskId]) => projectId === project.id && taskId === task.id)
          ? { ...task, excludedWeeks: (task.excludedWeeks || []).filter((week) => week !== undo.startDate) } : task) })) };
  }
  function copyWeekPlan(week) {
    const projects = new Map();
    week.days.forEach((day, dayIndex) => day.tasks.forEach((task) => {
      const key = task.projectId || '';
      if (!projects.has(key)) projects.set(key, { id: crypto.randomUUID(), title: task.projectTitle || 'Week of ' + week.startDate, dueDate: '', tasks: new Map() });
      const project = projects.get(key);
      const taskKey = task.projectTaskId || task.id;
      if (!project.tasks.has(taskKey)) project.tasks.set(taskKey, { id: crypto.randomUUID(), title: task.title,
        level: task.level || 'medium', completed: false, days: [] });
      const days = project.tasks.get(taskKey).days;
      if (!days.includes(dayIndex)) days.push(dayIndex);
    }));
    return { format: 'ocean-project-plan', version: 1,
      projects: [...projects.values()].map((project) => ({ ...project, tasks: [...project.tasks.values()] })) };
  }
  const model = { validateHiddenWeeks, validateUndo, removeWeek, restoreWeek, copyWeekPlan };
  if (typeof module !== 'undefined' && module.exports) module.exports = model;
  else root.ArchiveActions = model;
})(typeof window === 'undefined' ? globalThis : window);

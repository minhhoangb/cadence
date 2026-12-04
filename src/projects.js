(() => {
  'use strict';
  const { DAYS, newProject, newTask, validateProjects, importPlan, plannerTasks, weekStart, assignedDays, assignDateRange } = window.ProjectPlan;
  const list = document.getElementById('project-list');
  const status = document.getElementById('project-status');
  const undoButton = document.getElementById('project-undo');
  const dialog = document.getElementById('plan-dialog');
  const planText = document.getElementById('plan-text');
  const planError = document.getElementById('plan-error');
  const planApply = document.getElementById('plan-apply');
  let undoState = null;
  let projects;
  let storageFailed = false;
  let needsMigration = false;
  try {
    const saved = localStorage.getItem('ocean_projects');
    projects = saved === null ? [newProject('New project')] : validateProjects(JSON.parse(saved));
    needsMigration = saved !== null && JSON.stringify(projects) !== saved;
  } catch {
    projects = [];
    storageFailed = true;
    status.textContent = 'Projects could not be loaded. Reload the app to retry; saved data has not been replaced.';
  }

  function announce(message) { status.textContent = message; }
  function save(keepUndo = false) {
    if (!keepUndo) { undoState = null; undoButton.hidden = true; }
    if (storageFailed) {
      announce('Changes are not saved: reload the app to retry loading your projects.');
      return false;
    }
    try {
      localStorage.setItem('ocean_projects', JSON.stringify(projects));
      announce('Saved on this device.');
      updateOverview();
      document.dispatchEvent(new Event('project-plan-changed'));
      return true;
    } catch {
      announce('Could not save changes. Copy your plan to keep a backup, then try again.');
      return false;
    }
  }
  function remember() {
    undoState = JSON.stringify(projects);
    undoButton.hidden = false;
  }
  function button(label, className, text) {
    const element = document.createElement('button');
    element.type = 'button';
    element.className = className;
    element.setAttribute('aria-label', label);
    element.title = label;
    element.textContent = text;
    return element;
  }
  function updateOverview() {
    const tasks = projects.flatMap((project) => project.tasks);
    document.getElementById('project-overview').textContent = projects.length + (projects.length === 1 ? ' project' : ' projects') + ' · ' + tasks.filter((task) => task.completed).length + ' of ' + tasks.length + ' tasks done';
  }
  function selectedWeek() {
    return window.PlannerWorkspace?.getSelectedWeek() || window.WeekNavigation.describeWeek(0).monday;
  }
  function render(focusId, focusGrip = false) {
    const monday = selectedWeek();
    const week = weekStart(monday);
    const sunday = new Date(monday);
    sunday.setDate(sunday.getDate() + 6);
    const shortDate = (date) => date.toLocaleDateString('en-US', { month: 'short', day: 'numeric', year: 'numeric' });
    document.getElementById('project-schedule-week').textContent = shortDate(monday) + ' – ' + shortDate(sunday);
    updateOverview();
    list.replaceChildren();
    projects.forEach((project, index) => {
      const card = document.createElement('article');
      card.className = 'project-card';
      card.dataset.projectId = project.id;
      card.setAttribute('aria-label', 'Project ' + project.title);
      const header = document.createElement('header');
      header.className = 'project-card-header';

      const move = button('Move project up or down with arrow keys', 'project-grip', '⠿');
      move.disabled = projects.length < 2;
      move.addEventListener('keydown', (event) => {
        const next = index + (event.key === 'ArrowUp' ? -1 : event.key === 'ArrowDown' ? 1 : 0);
        if (next === index) return;
        event.preventDefault();
        if (next < 0 || next >= projects.length) return;
        [projects[index], projects[next]] = [projects[next], projects[index]];
        save(); render(project.id, true);
      });
      header.append(move);

      const title = document.createElement('input');
      title.className = 'project-name';
      title.value = project.title;
      title.maxLength = 500;
      title.setAttribute('aria-label', 'Project name');
      title.addEventListener('input', () => {
        if (!title.value.trim()) return;
        project.title = title.value.trim();
        card.setAttribute('aria-label', 'Project ' + project.title);
        removeProject.setAttribute('aria-label', 'Delete project ' + project.title);
        removeProject.title = 'Delete project ' + project.title;
        save();
      });
      title.addEventListener('blur', () => { title.value = project.title; });
      header.append(title);

      const completed = project.tasks.filter((task) => task.completed).length;
      const progress = document.createElement('progress');
      progress.className = 'project-progress';
      progress.max = project.tasks.length || 1;
      progress.value = completed;
      progress.setAttribute('aria-label', 'Project progress');
      progress.title = completed + ' of ' + project.tasks.length + ' tasks completed';
      const progressGroup = document.createElement('div');
      progressGroup.className = 'project-progress-group';
      const progressCount = document.createElement('span');
      progressCount.className = 'project-progress-count';
      progressCount.textContent = completed + ' / ' + project.tasks.length;
      progressGroup.append(progressCount, progress);
      header.append(progressGroup);

      const deadline = document.createElement('details');
      deadline.className = 'project-deadline';
      const clock = document.createElement('summary');
      clock.className = 'project-icon-button';
      clock.setAttribute('aria-label', 'Assign project date range');
      clock.title = project.assignFrom ? 'Assign from ' + project.assignFrom + ' to ' + project.dueDate : 'Assign project date range';
      clock.innerHTML = '<svg viewBox="0 0 24 24" aria-hidden="true"><rect x="4" y="5" width="16" height="15" rx="3"/><path d="M8 3v4M16 3v4M4 10h16"/></svg>';
      const dueText = document.createElement('span');
      dueText.textContent = project.dueDate || 'Due date';
      clock.append(dueText);
      deadline.append(clock);
      const rangeForm = document.createElement('form');
      rangeForm.className = 'project-date-picker';
      const rangeTitle = document.createElement('strong');
      rangeTitle.textContent = 'Assignment dates';
      rangeForm.append(rangeTitle);
      const fromLabel = document.createElement('label');
      fromLabel.append('Assign from day');
      const fromDate = document.createElement('input');
      fromDate.type = 'date';
      fromDate.className = 'project-assign-from';
      fromDate.value = project.assignFrom || week;
      fromDate.required = true;
      fromDate.setAttribute('aria-label', 'Assign from day');
      fromLabel.append(fromDate);
      const toLabel = document.createElement('label');
      toLabel.append('To day');
      const toDate = document.createElement('input');
      toDate.type = 'date';
      toDate.className = 'project-assign-to';
      toDate.value = project.dueDate || [sunday.getFullYear(), String(sunday.getMonth() + 1).padStart(2, '0'), String(sunday.getDate()).padStart(2, '0')].join('-');
      toDate.required = true;
      toDate.setAttribute('aria-label', 'To day');
      toLabel.append(toDate);
      const rangeHint = document.createElement('p');
      rangeHint.className = 'project-range-hint';
      rangeHint.id = 'project-range-hint-' + project.id;
      rangeHint.textContent = 'Repeat each task’s selected Mon–Sun days within these dates, including the first and last day.';
      const rangeError = document.createElement('p');
      rangeError.className = 'project-range-error';
      rangeError.id = 'project-range-error-' + project.id;
      rangeError.setAttribute('role', 'alert');
      fromDate.setAttribute('aria-describedby', rangeHint.id + ' ' + rangeError.id);
      toDate.setAttribute('aria-describedby', rangeHint.id + ' ' + rangeError.id);
      fromDate.addEventListener('input', () => {
        toDate.min = fromDate.value; rangeError.textContent = '';
        fromDate.setAttribute('aria-invalid', 'false'); toDate.setAttribute('aria-invalid', 'false');
      });
      toDate.addEventListener('input', () => {
        fromDate.max = toDate.value; rangeError.textContent = '';
        fromDate.setAttribute('aria-invalid', 'false'); toDate.setAttribute('aria-invalid', 'false');
      });
      const rangeActions = document.createElement('div');
      rangeActions.className = 'project-range-actions';
      const cancelRange = button('Cancel assignment dates', 'project-text-button', 'Cancel');
      cancelRange.addEventListener('click', () => { deadline.open = false; clock.focus(); });
      const applyRange = button('Assign dates', 'project-primary-button', 'Assign dates');
      applyRange.type = 'submit';
      rangeActions.append(cancelRange, applyRange);
      rangeForm.append(fromLabel, toLabel, rangeHint, rangeError, rangeActions);
      rangeForm.addEventListener('submit', (event) => {
        event.preventDefault();
        let next;
        try {
          const source = project.assignFrom ? project : { ...project,
            tasks: project.tasks.map((task) => ({ ...task, days: assignedDays(task, monday) })) };
          next = assignDateRange(source, fromDate.value, toDate.value);
        }
        catch (error) {
          rangeError.textContent = error.message;
          fromDate.setAttribute('aria-invalid', 'true'); toDate.setAttribute('aria-invalid', 'true');
          fromDate.focus();
          return;
        }
        const previous = { ...project };
        Object.assign(project, next);
        if (!save()) {
          Object.assign(project, previous);
          rangeError.textContent = 'Could not save assignment dates. Your schedule has not been changed. Try again.';
          return;
        }
        render();
        [...list.children].find((item) => item.dataset.projectId === project.id)?.querySelector('.project-deadline')?.querySelector('summary')?.focus();
        announce('Assigned selected weekdays from ' + project.assignFrom + ' to ' + project.dueDate + '.');
      });
      deadline.append(rangeForm);
      header.append(deadline);

      const removeProject = button('Delete project ' + project.title, 'project-icon-button', '×');
      removeProject.addEventListener('click', () => {
        remember();
        projects = projects.filter((item) => item !== project);
        const saved = save(true); render();
        if (saved) announce('Project removed. Use Undo to restore it.');
      });
      header.append(removeProject);
      card.append(header);
      if (project.assignFrom) {
        const rangeSummary = document.createElement('p');
        rangeSummary.className = 'project-range-summary';
        rangeSummary.textContent = project.assignFrom + ' → ' + project.dueDate + ' · selected weekdays';
        card.append(rangeSummary);
      }

      const taskList = document.createElement('ul');
      taskList.className = 'project-task-list';
      project.tasks.forEach((task) => {
        const row = document.createElement('li');
        row.className = 'project-task' + (task.completed ? ' is-complete' : '');
        const check = document.createElement('input');
        check.type = 'checkbox';
        check.className = 'project-task-check';
        check.checked = task.completed;
        check.setAttribute('aria-label', 'Complete ' + (task.title || 'task'));
        check.addEventListener('change', () => {
          task.completed = check.checked;
          row.classList.toggle('is-complete', task.completed);
          progress.value = project.tasks.filter((item) => item.completed).length;
          progress.title = progress.value + ' of ' + project.tasks.length + ' tasks completed';
          progressCount.textContent = progress.value + ' / ' + project.tasks.length;
          save();
        });
        row.append(check);

        const taskTitle = document.createElement('input');
        taskTitle.className = 'project-task-title';
        taskTitle.value = task.title;
        taskTitle.placeholder = 'Task...';
        taskTitle.maxLength = 500;
        taskTitle.setAttribute('aria-label', 'Task name');
        taskTitle.addEventListener('input', () => {
          task.title = taskTitle.value.trim();
          check.setAttribute('aria-label', 'Complete ' + (task.title || 'task'));
          difficulty.setAttribute('aria-label', 'Difficulty for ' + (task.title || 'untitled task'));
          legend.textContent = 'Assign days for ' + (task.title || 'untitled task');
          remove.setAttribute('aria-label', 'Delete task ' + (task.title || 'untitled'));
          remove.title = 'Delete task ' + (task.title || 'untitled');
          save();
        });
        taskTitle.addEventListener('blur', () => { taskTitle.value = task.title; });
        taskTitle.addEventListener('keydown', (event) => {
          if (event.key === 'Enter' && !event.isComposing && event.keyCode !== 229 && !event.repeat) {
            event.preventDefault();
            add.click();
          }
        });
        row.append(taskTitle);

        const difficulty = document.createElement('select');
        difficulty.className = 'project-task-difficulty';
        difficulty.setAttribute('aria-label', 'Difficulty for ' + (task.title || 'untitled task'));
        ['easy', 'medium', 'hard'].forEach((level) => {
          const option = document.createElement('option');
          option.value = level;
          option.textContent = level[0].toUpperCase() + level.slice(1);
          difficulty.append(option);
        });
        difficulty.value = task.level;
        difficulty.addEventListener('change', () => {
          const previous = task.level;
          task.level = difficulty.value;
          if (!save()) { task.level = previous; difficulty.value = previous; }
        });
        row.append(difficulty);

        const picker = document.createElement('fieldset');
        picker.className = 'project-weekdays';
        const legend = document.createElement('legend');
        legend.textContent = 'Assign days for ' + (task.title || 'untitled task');
        picker.append(legend);
        DAYS.forEach((day, dayIndex) => {
          const label = document.createElement('label');
          label.title = project.assignFrom ? 'Assign every ' + day + ' from ' + project.assignFrom + ' to ' + project.dueDate : 'Assign to ' + day + ' in week of ' + week;
          const input = document.createElement('input');
          input.type = 'checkbox';
          input.checked = (project.assignFrom ? task.days : assignedDays(task, monday)).includes(dayIndex);
          input.addEventListener('change', () => {
            updateLinkedTask(project.id, task.id, (current) => {
              const days = project.assignFrom ? current.days : assignedDays(current, monday);
              const next = input.checked ? [...new Set([...days, dayIndex])].sort((a, b) => a - b) : days.filter((value) => value !== dayIndex);
              if (project.assignFrom) {
                const ranged = assignDateRange({ ...project, tasks: [{ ...current, days: next }] }, project.assignFrom, project.dueDate);
                Object.assign(current, ranged.tasks[0]);
                return;
              }
              current.weekDays = { ...current.weekDays, [week]: next };
              current.days = next;
              if (input.checked) current.excludedWeeks = (current.excludedWeeks || []).filter((value) => value !== week);
            });
          });
          const dayName = document.createElement('span');
          dayName.textContent = day;
          label.append(input, dayName);
          picker.append(label);
        });
        row.append(picker);

        const remove = button('Delete task ' + (task.title || 'untitled'), 'project-icon-button project-task-remove', '×');
        remove.addEventListener('click', () => {
          remember();
          project.tasks = project.tasks.filter((item) => item !== task);
          const saved = save(true); render();
          if (saved) announce('Task removed. Use Undo to restore it.');
        });
        row.append(remove);
        taskList.append(row);
      });
      card.append(taskList);
      if (!project.tasks.length) {
        const empty = document.createElement('p');
        empty.className = 'project-empty-tasks';
        empty.textContent = 'Add a task, then choose its days.';
        card.append(empty);
      }

      const add = button('Add task', 'project-add-task', '');
      const plus = document.createElement('span');
      plus.setAttribute('aria-hidden', 'true');
      plus.textContent = '+';
      const label = document.createElement('span');
      label.textContent = 'Add task';
      add.append(plus, label);
      add.addEventListener('click', () => {
        if (project.tasks.length >= 500) { announce('A project can contain up to 500 tasks.'); return; }
        project.tasks.push({ ...newTask(''), weekDays: {} });
        save(); render(project.id);
      });
      card.append(add);

      list.append(card);
      if (focusId === project.id) {
        requestAnimationFrame(() => {
          if (focusGrip) move.focus();
          else card.querySelector('.project-task:last-child .project-task-title')?.focus();
        });
      }
    });
    document.getElementById('project-empty').hidden = projects.length > 0;
  }

  document.getElementById('project-add').addEventListener('click', () => {
    if (projects.length >= 100) { announce('A plan can contain up to 100 projects.'); return; }
    const project = newProject('New project');
    projects.push(project); save(); render();
    const name = list.lastElementChild.querySelector('.project-name');
    name.focus(); name.select();
  });
  undoButton.addEventListener('click', () => {
    if (!undoState) return;
    projects = validateProjects(JSON.parse(undoState));
    undoState = null; undoButton.hidden = true;
    const saved = save(); render();
    if (saved) announce('Restored.');
  });

  function openPlan(mode, value = '') {
    dialog.dataset.mode = mode;
    document.getElementById('plan-dialog-title').textContent = mode === 'copy' ? 'Copy plan' : 'Paste plan';
    document.getElementById('plan-text-label').textContent = mode === 'copy' ? 'Copy this plan to keep or reuse it.' : 'Paste a copied plan. Projects will be added to your existing plan.';
    planText.value = value;
    planText.readOnly = mode === 'copy';
    planError.textContent = '';
    planApply.textContent = mode === 'copy' ? 'Copy to clipboard' : 'Add projects';
    dialog.showModal(); planText.focus();
    if (mode === 'copy') planText.select();
  }
  document.getElementById('project-copy').addEventListener('click', async () => {
    const text = JSON.stringify({ format: 'ocean-project-plan', version: 1, projects }, null, 2);
    try {
      await navigator.clipboard.writeText(text);
      announce('Plan copied. Use Paste plan to reuse it.');
    } catch { openPlan('copy', text); }
  });
  document.getElementById('project-paste').addEventListener('click', () => openPlan('paste'));
  document.getElementById('plan-cancel').addEventListener('click', () => dialog.close());
  document.getElementById('plan-form').addEventListener('submit', async (event) => {
    event.preventDefault();
    if (dialog.dataset.mode === 'copy') {
      try {
        await navigator.clipboard.writeText(planText.value);
        dialog.close(); announce('Plan copied.');
      } catch {
        planError.textContent = 'Clipboard access is unavailable. Select the text and press Ctrl+C.';
        planText.focus(); planText.select();
      }
      return;
    }
    try {
      const imported = importPlan(planText.value, selectedWeek());
      if (projects.length + imported.length > 100) throw new Error('A plan can contain up to 100 projects.');
      if (!imported.length) throw new Error('This plan contains no projects.');
      remember();
      projects.push(...imported);
      const saved = save(true); render(); dialog.close();
      if (saved) announce('Added ' + imported.length + ' project(s). Use Undo to revert.');
    } catch (error) { planError.textContent = error.message; }
  });
  document.addEventListener('click', (event) => {
    document.querySelectorAll('.project-card details[open]').forEach((details) => {
      if (!details.contains(event.target)) details.open = false;
    });
  });
  document.addEventListener('keydown', (event) => {
    if (event.key !== 'Escape') return;
    document.querySelectorAll('.project-card details[open]').forEach((details) => {
      details.open = false;
      details.querySelector('summary').focus();
    });
  });
  function updateLinkedTask(projectId, taskId, change) {
    const task = projects.find((project) => project.id === projectId)?.tasks.find((item) => item.id === taskId);
    if (!task) return false;
    const previous = { ...task, days: [...task.days] };
    change(task);
    const saved = save();
    if (!saved) Object.assign(task, previous);
    render();
    return saved;
  }
  window.ProjectWorkspace = {
    reload: () => {
      const next = validateProjects(JSON.parse(localStorage.getItem('ocean_projects') || '[]'));
      projects = next; storageFailed = false; undoState = null; undoButton.hidden = true;
      render();
      document.dispatchEvent(new Event('project-plan-changed'));
    },
    getTasksForWeek: (monday) => plannerTasks(projects, monday),
    deleteTask: (projectId, taskId) => {
      const project = projects.find((item) => item.id === projectId);
      if (!project?.tasks.some((task) => task.id === taskId)) return false;
      const previousTasks = project.tasks;
      const previousUndo = undoState;
      remember();
      project.tasks = project.tasks.filter((task) => task.id !== taskId);
      const saved = save(true);
      if (!saved) {
        project.tasks = previousTasks;
        undoState = previousUndo;
        undoButton.hidden = !undoState;
      }
      render();
      if (saved) announce('Task removed. Use Undo in Project to restore it.');
      return saved;
    },
    editTask: (projectId, taskId, title, level) => {
      if (typeof title !== 'string' || !title.trim() || title.trim().length > 500 ||
          !['easy', 'medium', 'hard'].includes(level)) return false;
      return updateLinkedTask(projectId, taskId, (task) => { task.title = title.trim(); task.level = level; });
    },
    setTaskCompleted: (projectId, taskId, completed) => updateLinkedTask(projectId, taskId, (task) => { task.completed = completed; }),
    assignDay: (projectId, taskId, dateStr) => {
      if (typeof dateStr !== 'string' || !/^\d{4}-\d{2}-\d{2}$/.test(dateStr) ||
          !Number.isFinite(Date.parse(dateStr)) || new Date(dateStr).toISOString().slice(0, 10) !== dateStr) return false;
      const date = new Date(dateStr + 'T12:00:00');
      const week = weekStart(date);
      const day = (date.getDay() + 6) % 7;
      return updateLinkedTask(projectId, taskId, (task) => {
        task.weekDays = { ...task.weekDays, [week]: [...new Set([...assignedDays(task, date), day])].sort((a, b) => a - b) };
        if (task.excludedWeeks) task.excludedWeeks = task.excludedWeeks.filter((value) => value !== week);
        if (!projects.find((project) => project.id === projectId).assignFrom) task.days = task.weekDays[week];
      });
    },
    unassignDay: (projectId, taskId, day, dateStr) => updateLinkedTask(projectId, taskId, (task) => {
      const monday = dateStr ? new Date(dateStr + 'T12:00:00') : selectedWeek();
      const week = weekStart(monday);
      task.weekDays = { ...task.weekDays, [week]: assignedDays(task, monday).filter((value) => value !== day) };
      if (!projects.find((project) => project.id === projectId).assignFrom) task.days = task.weekDays[week];
    }),
  };
  window.CadenceAgentAdapters = { ...window.CadenceAgentAdapters, projects: {
    read() {
      if (storageFailed) throw Object.assign(new Error('Project storage could not be loaded.'), { code: 'storage_error' });
      const raw = localStorage.getItem('ocean_projects');
      if (raw !== null && JSON.stringify(validateProjects(JSON.parse(raw))) !== JSON.stringify(projects)) throw Object.assign(new Error('Projects changed outside this view. Reopen the app.'), { code: 'conflict' });
      return projects;
    },
    busy: () => !!document.querySelector('dialog[open], .task-creator-box, .project-deadline[open]') || document.activeElement?.matches('input, textarea, select, [contenteditable="true"]'),
    write(next) {
      const previous = projects;
      projects = validateProjects(next);
      if (!save()) { projects = previous; return false; }
      render();
      return true;
    },
  } };
  document.querySelector('.nav-item[data-view="project"]').addEventListener('click', () => render());
  if (needsMigration && !save()) storageFailed = true;
  render();
  document.dispatchEvent(new Event('project-plan-changed'));
})();

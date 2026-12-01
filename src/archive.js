(() => {
  'use strict';
  const list = document.getElementById('archive-weeks');
  const empty = document.getElementById('archive-empty');
  const status = document.getElementById('archive-status');
  const total = document.getElementById('archive-total');
  const clearButton = document.getElementById('archive-clear-all');
  const restoreButton = document.getElementById('archive-restore');
  const undoButton = document.getElementById('archive-undo');
  const dialog = document.getElementById('archive-dialog');
  const confirmField = document.getElementById('archive-confirm-field');
  const confirmInput = document.getElementById('archive-confirm-input');
  const copyText = document.getElementById('archive-copy-text');
  const actionError = document.getElementById('archive-action-error');
  const applyButton = document.getElementById('archive-action-apply');
  let visibleWeeks = [];
  let hiddenWeeks = [];
  let pendingAction = null;
  let lastUndo = null;
  const DAYS = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'];
  const shortDate = (day) => new Date(day + 'T12:00:00').toLocaleDateString('en-US', { month: 'short', day: 'numeric' });
  const escape = (value) => String(value).replace(/[&<>"']/g, (char) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[char]));
  function readArchiveData() {
    return {
      tasks: window.PlannerGroups.normalizeTasks(JSON.parse(localStorage.getItem('ocean_tasks') || '[]')),
      projects: window.ProjectPlan.validateProjects(JSON.parse(localStorage.getItem('ocean_projects') || '[]')),
      history: window.PlannerGroups.normalizeTasks(JSON.parse(localStorage.getItem('ocean_archive_tasks') || '[]')),
    };
  }
  function saveArchiveData(data, undo = lastUndo) {
    const changes = [['ocean_tasks', data.tasks], ['ocean_projects', data.projects], ['ocean_archive_tasks', data.history], ['ocean_archive_undo', undo]];
    const written = [];
    try {
      changes.forEach(([key, value]) => {
        const previous = localStorage.getItem(key);
        localStorage.setItem(key, JSON.stringify(value));
        written.push([key, previous]);
      });
    } catch (error) {
      written.reverse().forEach(([key, previous]) => {
        if (previous === null) localStorage.removeItem(key);
        else localStorage.setItem(key, previous);
      });
      throw error;
    }
  }
  function renderArchive() {
    const opened = new Set([...list.querySelectorAll('details[open]')].map((week) => week.dataset.week));
    clearButton.disabled = true;
    try {
      const { tasks, projects, history } = readArchiveData();
      lastUndo = window.ArchiveActions.validateUndo(JSON.parse(localStorage.getItem('ocean_archive_undo') || 'null'));
      const today = window.PlannerGroups.reminderDefaults('today').dateStr;
      const projectTasks = window.ProjectPlan.allPlannerTasks(projects);
      const saved = localStorage.getItem('ocean_archive_tasks');
      const allWeeks = window.PlannerGroups.archiveWeeks(tasks.concat(projectTasks), today, history);
      hiddenWeeks = window.ArchiveActions.validateHiddenWeeks(JSON.parse(localStorage.getItem('ocean_archive_hidden_weeks') || '[]'));
      const weeks = allWeeks.filter((week) => !hiddenWeeks.includes(week.startDate));
      visibleWeeks = weeks;
      const snapshot = JSON.stringify(history.filter((task) => task.archiveDeletedBy).concat(allWeeks.flatMap((week) => week.days.flatMap((day) => day.tasks))));
      if (snapshot !== (saved || '[]')) localStorage.setItem('ocean_archive_tasks', snapshot);
      status.replaceChildren();
      list.replaceChildren();
      empty.hidden = weeks.length > 0;
      document.getElementById('archive-empty-title').textContent = hiddenWeeks.length ? 'No archived weeks shown' : 'No weeks planned yet';
      document.getElementById('archive-empty-description').textContent = hiddenWeeks.length ? 'Your tasks and history are kept. Use Restore history to show the cleared weeks again.' : 'Assign tasks in Planner or Project to see your weekly progress.';
      total.textContent = weeks.length + (weeks.length === 1 ? ' WEEK' : ' WEEKS');
      clearButton.disabled = !weeks.length;
      restoreButton.hidden = !hiddenWeeks.length;
      undoButton.hidden = !lastUndo;
      let year = '';
      weeks.forEach((week) => {
        if (year !== week.year) {
          year = week.year;
          const heading = document.createElement('h2');
          heading.className = 'archive-year'; heading.textContent = year;
          list.append(heading);
        }
        const details = document.createElement('details');
        details.className = 'archive-week' + (week.state === 'current' ? ' is-current' : ''); details.dataset.week = week.startDate;
        details.open = opened.has(week.startDate);
        const weekLabel = { current: 'THIS WEEK', past: 'PAST WEEK', upcoming: 'UPCOMING' }[week.state];
        const metric = week.state === 'current' ? week.count + '<span>/' + week.total + '</span>' :
          week.state === 'past' ? week.percentage + '%' : String(week.total);
        const summary = document.createElement('summary');
        summary.className = 'archive-week-summary';
        summary.setAttribute('aria-label', shortDate(week.startDate) + ' – ' + shortDate(week.endDate) + ', ' + weekLabel + ', ' + week.count + ' of ' + week.total + ' tasks done' + (week.state === 'past' ? ', ' + week.percentage + '%' : ''));
        summary.innerHTML = '<span class="archive-week-heading"><strong>' + shortDate(week.startDate) + ' – ' + shortDate(week.endDate) + '</strong><span>' + weekLabel + '</span></span>' +
          '<span class="archive-week-bars" aria-hidden="true">' + week.days.map((day, dayIndex) => {
            const done = day.tasks.filter((task) => task.completed).length;
            const progress = day.tasks.length ? done / day.tasks.length * 100 : 0;
            return '<span class="' + (day.dateStr === today ? 'is-today' : '') + '" title="' + DAYS[dayIndex] + ': ' + done + '/' + day.tasks.length + ' done"><i class="' + (day.tasks.length ? 'has-tasks ' + (done === day.tasks.length ? 'is-day-complete' : 'is-day-incomplete') : '') + '" style="--bar-height:' + (day.tasks.length ? 40 : 0) + 'px;--bar-fill:' + progress + '%"></i><span>' + DAYS[dayIndex].slice(0, 1) + '</span></span>';
          }).join('') + '</span>' +
          '<span class="archive-week-count"><strong>' + metric + '</strong><span>' + (week.state === 'upcoming' ? 'PLANNED' : 'DONE') + '</span></span>';
        const actions = document.createElement('span'); actions.className = 'archive-week-actions';
        const copy = document.createElement('button'); copy.type = 'button'; copy.className = 'archive-week-action';
        copy.setAttribute('aria-label', 'Copy tasks for ' + shortDate(week.startDate) + ' – ' + shortDate(week.endDate));
        copy.title = 'Copy week plan';
        copy.innerHTML = '<svg viewBox="0 0 24 24" aria-hidden="true"><rect x="8" y="8" width="12" height="12" rx="2"/><path d="M16 8V5a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v9a2 2 0 0 0 2 2h3"/></svg>';
        copy.addEventListener('click', (event) => { event.preventDefault(); event.stopPropagation(); copyWeek(week); });
        const remove = document.createElement('button'); remove.type = 'button'; remove.className = 'archive-week-action';
        remove.setAttribute('aria-label', 'Delete week ' + shortDate(week.startDate) + ' – ' + shortDate(week.endDate));
        remove.title = 'Delete week'; remove.textContent = '×';
        remove.addEventListener('click', (event) => { event.preventDefault(); event.stopPropagation(); openAction('delete', week); });
        actions.append(copy, remove); summary.append(actions);
        const days = document.createElement('div');
        days.className = 'archive-days';
        week.days.forEach((day, dayIndex) => {
          const section = document.createElement('section');
          section.className = 'archive-day';
          section.setAttribute('aria-label', new Date(day.dateStr + 'T12:00:00').toLocaleDateString('en-US', { weekday: 'long', month: 'long', day: 'numeric', year: 'numeric' }));
          const heading = document.createElement('h3');
          heading.innerHTML = '<span>' + DAYS[dayIndex] + '<time datetime="' + day.dateStr + '">' + shortDate(day.dateStr) + '</time></span><span class="archive-day-count">' + day.tasks.length + '</span>';
          const tasks = document.createElement('ul');
          day.tasks.forEach((task) => {
            const item = document.createElement('li');
            item.className = 'archive-task' + (task.completed ? ' is-complete' : ''); item.dataset.taskId = task.id;
            item.setAttribute('aria-label', task.title + (task.completed ? ', completed' : ', not completed'));
            const difficulty = ['easy', 'medium', 'hard'].includes(task.level) ? task.level : 'medium';
            const filled = { easy: 1, medium: 2, hard: 3 }[difficulty];
            item.innerHTML = '<svg class="archive-check" viewBox="0 0 24 24" aria-hidden="true">' + (task.completed ? '<path d="m6 12 4 4 8-9"/>' : '') + '</svg><span class="archive-task-title">' + escape(task.title) + '</span>' +
              '<span class="level-dots" role="img" aria-label="Difficulty: ' + difficulty + '">' + Array.from({ length: 3 }, (_, dot) => '<span class="level-dot' + (dot < filled ? ' filled' : '') + '"></span>').join('') + '</span>';
            if (task.projectTitle) {
              const project = document.createElement('span'); project.className = 'archive-task-planned';
              project.textContent = task.projectTitle; item.append(project);
            }
            tasks.append(item);
          });
          section.append(heading, tasks);
          if (!day.tasks.length) {
            const none = document.createElement('p'); none.className = 'archive-day-empty'; none.textContent = 'No tasks'; section.append(none);
          }
          days.append(section);
        });
        details.append(summary, days); list.append(details);
      });
    } catch {
      list.replaceChildren(); total.textContent = ''; empty.hidden = true;
      status.textContent = 'Could not load or save weekly history. Saved data has not been changed. ';
      const retry = document.createElement('button'); retry.type = 'button'; retry.textContent = 'Try again';
      retry.addEventListener('click', renderArchive); status.append(retry);
    }
  }
  function openAction(type, week = null, text = '') {
    pendingAction = { type, week, starts: visibleWeeks.map((item) => item.startDate) };
    actionError.textContent = '';
    confirmInput.value = '';
    confirmField.hidden = type !== 'clear';
    copyText.hidden = type !== 'copy';
    copyText.value = text;
    applyButton.hidden = type === 'copy';
    applyButton.disabled = type === 'clear';
    applyButton.textContent = type === 'clear' ? 'Comfirm' : 'Delete week';
    document.getElementById('archive-action-cancel').textContent = type === 'copy' ? 'Close' : 'Cancel';
    document.getElementById('archive-dialog-title').textContent = type === 'clear' ? 'Clear all archived weeks?' :
      type === 'delete' ? 'Delete ' + shortDate(week.startDate) + ' – ' + shortDate(week.endDate) + '?' : 'Copy week plan';
    document.getElementById('archive-dialog-description').textContent = type === 'clear' ?
      'Remove all ' + pendingAction.starts.length + ' weeks from Archive. Tasks and saved data will be kept. Use Restore history to show them again.' :
      type === 'delete' ? 'Delete all ' + week.total + ' scheduled tasks in this week from Planner and Archive. Other assigned weeks of Project tasks stay unchanged. You can undo this deletion.' :
      'Clipboard access is unavailable. Select this plan and press Ctrl+C, then use Paste plan in Project.';
    dialog.showModal();
    if (type === 'clear') confirmInput.focus();
    else if (type === 'copy') { copyText.focus(); copyText.select(); }
    else document.getElementById('archive-action-cancel').focus();
  }
  async function copyWeek(week) {
    const text = JSON.stringify(window.ArchiveActions.copyWeekPlan(week), null, 2);
    try {
      await navigator.clipboard.writeText(text);
      status.textContent = 'Week plan copied. Use Paste plan in Project to reuse it.';
    } catch { openAction('copy', week, text); }
  }
  clearButton.addEventListener('click', () => { if (visibleWeeks.length) openAction('clear'); });
  confirmInput.addEventListener('input', () => { applyButton.disabled = confirmInput.value !== 'Comfirm'; });
  document.getElementById('archive-action-cancel').addEventListener('click', () => { pendingAction = null; dialog.close(); });
  document.getElementById('archive-action-form').addEventListener('submit', (event) => {
    event.preventDefault();
    if (!pendingAction || pendingAction.type === 'copy') return;
    if (pendingAction.type === 'clear' && confirmInput.value !== 'Comfirm') return;
    try {
      if (pendingAction.type === 'clear') {
        const hidden = window.ArchiveActions.validateHiddenWeeks(JSON.parse(localStorage.getItem('ocean_archive_hidden_weeks') || '[]'));
        localStorage.setItem('ocean_archive_hidden_weeks', JSON.stringify([...new Set(hidden.concat(pendingAction.starts))]));
      } else {
        const result = window.ArchiveActions.removeWeek(readArchiveData(), pendingAction.week);
        saveArchiveData(result, result.undo);
        lastUndo = result.undo;
        window.ProjectWorkspace.reload();
      }
      pendingAction = null;
      dialog.close(); renderArchive();
    } catch { actionError.textContent = 'Could not save this change. Please try again.'; }
  });
  restoreButton.addEventListener('click', () => {
    try { localStorage.setItem('ocean_archive_hidden_weeks', '[]'); renderArchive(); }
    catch { status.textContent = 'Could not restore history. Please try again.'; }
  });
  undoButton.addEventListener('click', () => {
    if (!lastUndo) return;
    try {
      saveArchiveData(window.ArchiveActions.restoreWeek(readArchiveData(), lastUndo), null);
      lastUndo = null; window.ProjectWorkspace.reload(); renderArchive();
    } catch { status.textContent = 'Could not undo the deletion. Please try again.'; }
  });
  document.getElementById('archive-open-planner').addEventListener('click', () => document.querySelector('.nav-item[data-view="plan"]').click());
  document.querySelector('.nav-item[data-view="archive"]').addEventListener('click', renderArchive);
  document.addEventListener('planner-tasks-changed', renderArchive);
  document.addEventListener('project-plan-changed', renderArchive);
  window.addEventListener('storage', (event) => { if (['ocean_tasks', 'ocean_projects', 'ocean_archive_tasks', 'ocean_archive_hidden_weeks', 'ocean_archive_undo'].includes(event.key) || event.key === null) renderArchive(); });
  renderArchive();
})();

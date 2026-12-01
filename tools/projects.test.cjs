const assert = require('node:assert/strict');
const { newProject, newTask, validateProjects, importPlan } = require('../src/projects-model.js');

const project = newProject('Launch');
project.tasks.push(newTask('Write a brief'));
project.tasks[0].days = [4, 0, 4];
const normalized = validateProjects([project]);
assert.deepEqual(normalized[0].tasks[0].days, [0, 4]);
assert.equal(normalized[0].tasks[0].completed, false);
assert.deepEqual(validateProjects([]), []);
const text = JSON.stringify({ format: 'ocean-project-plan', version: 1, projects: normalized });
const imported = importPlan(text);
assert.equal(imported[0].title, 'Launch');
assert.notEqual(imported[0].id, project.id);
assert.notEqual(imported[0].tasks[0].id, project.tasks[0].id);
assert.deepEqual(imported[0].tasks[0].days, [0, 4]);
assert.throws(() => importPlan('not json'), /Copy plan/);
assert.throws(() => importPlan('{"format":"other","version":1,"projects":[]}'), /Copy plan/);
assert.throws(() => importPlan(' '.repeat(1024 * 1024 + 1)), /too large/);
assert.throws(() => validateProjects({}), /100 projects/);
assert.throws(() => validateProjects([{ ...project, title: '' }]), /title/);
assert.throws(() => validateProjects([{ ...project, dueDate: '2026-02-30' }]), /due date/);
assert.throws(() => validateProjects([{ ...project, dueDate: null }]), /due date/);
assert.throws(() => validateProjects([{ ...project, tasks: [{ ...project.tasks[0], days: [7] }] }]), /weekdays/);
assert.throws(() => validateProjects([{ ...project, tasks: [{ ...project.tasks[0], completed: 'yes' }] }]), /completion/);
assert.throws(() => validateProjects(Array(101).fill(project)), /100 projects/);
const unsafeTitle = '<img src=x onerror=alert(1)>';
assert.equal(validateProjects([{ ...project, title: unsafeTitle }])[0].title, unsafeTitle);
console.log('Project plan checks passed: validation, import, unique IDs and weekday persistence.');


const blankProject = newProject('Checklist');
blankProject.tasks.push(newTask(''));
const savedBlank = validateProjects(JSON.parse(JSON.stringify([blankProject])));
assert.equal(savedBlank[0].tasks[0].title, '');
assert.equal(savedBlank[0].tasks[0].completed, false);
savedBlank[0].tasks[0].completed = true;
assert.equal(validateProjects(savedBlank)[0].tasks[0].completed, true);
const importedBlank = importPlan(JSON.stringify({ format: 'ocean-project-plan', version: 1, projects: savedBlank }));
assert.equal(importedBlank[0].tasks[0].title, '');
assert.notEqual(importedBlank[0].tasks[0].id, savedBlank[0].tasks[0].id);
assert.throws(() => validateProjects([{ ...blankProject, tasks: [{ ...blankProject.tasks[0], title: null }] }]), /Task titles/);
assert.throws(() => validateProjects([{ ...blankProject, tasks: [{ ...blankProject.tasks[0], title: 'x'.repeat(501) }] }]), /Task titles/);
console.log('Blank task rows passed: persistence, completion, copy/paste and title validation.');

const { plannerTasks } = require('../src/projects-model.js');
const scheduledProject = newProject('Study');
const scheduledTask = newTask('Prepare exam');
scheduledTask.days = [0, 2, 6];
scheduledProject.tasks.push(scheduledTask, { ...newTask(''), days: [1] });
const monday = new Date(2026, 11, 28);
scheduledTask.weekDays = { '2026-12-28': [0, 2, 6] };
const before = JSON.stringify(scheduledProject);
const scheduled = plannerTasks([scheduledProject], monday);
assert.deepEqual(scheduled.map(task => task.dateStr), ['2026-12-28', '2026-12-30', '2027-01-03']);
assert.equal(scheduled.length, 3);
assert.equal(scheduled[0].projectId, scheduledProject.id);
assert.equal(scheduled[0].projectTaskId, scheduledTask.id);
assert.equal(scheduled[0].projectTitle, 'Study');
assert.equal(scheduled[0].completed, false);
assert.equal(scheduled[0].level, 'medium');
assert.equal(new Set(scheduled.map(task => task.id)).size, 3);
assert.deepEqual(plannerTasks([scheduledProject], monday), scheduled);
assert.equal(JSON.stringify(scheduledProject), before);
assert.equal(monday.getDate(), 28);
const nextWeek = plannerTasks([scheduledProject], new Date(2027, 0, 4));
assert.deepEqual(nextWeek, [], 'Assigning weekdays must not repeat into another week');
assert.deepEqual(plannerTasks([scheduledProject], new Date(2036, 11, 29)), []);
scheduledTask.weekDays['2027-01-04'] = [4];
assert.deepEqual(plannerTasks([scheduledProject], new Date(2027, 0, 4)).map(task => task.dateStr), ['2027-01-08']);
assert.deepEqual(plannerTasks([scheduledProject], monday), scheduled, 'Assigning a second week preserves the first');
scheduledTask.completed = true;
assert(plannerTasks([scheduledProject], monday).every(task => task.completed));
scheduledTask.days = [2];
scheduledTask.weekDays['2026-12-28'] = [2];
assert.deepEqual(plannerTasks([scheduledProject], monday).map(task => task.dateStr), ['2026-12-30']);
scheduledProject.tasks = [];
assert.deepEqual(plannerTasks([scheduledProject], monday), []);
assert.deepEqual(plannerTasks([], monday), []);
console.log('Project-to-Planner assignments passed: every weekday, stable links, completion, unassigning, blank tasks and year boundaries.');

// Old plans keep Medium; explicit difficulty survives validation, reload and copy/paste.
assert.equal(newTask('Default difficulty').level, 'medium');
const legacyTask = { id: 'legacy', title: 'Older task', completed: false, days: [0] };
const legacyProject = { ...newProject('Legacy'), tasks: [legacyTask] };
assert.equal(validateProjects([legacyProject])[0].tasks[0].level, 'medium');
assert.equal(plannerTasks(validateProjects([legacyProject], monday), monday)[0].level, 'medium');
for (const level of ['easy', 'medium', 'hard']) {
  const plan = [{ ...legacyProject, tasks: [{ ...legacyTask, level }] }];
  const reloaded = validateProjects(JSON.parse(JSON.stringify(plan)), monday);
  assert.equal(reloaded[0].tasks[0].level, level);
  assert.equal(plannerTasks(reloaded, monday)[0].level, level);
  const copied = importPlan(JSON.stringify({ format: 'ocean-project-plan', version: 1, projects: plan }));
  assert.equal(copied[0].tasks[0].level, level);
}
for (const level of ['invalid', '', null, 3]) {
  assert.throws(() => validateProjects([{ ...legacyProject, tasks: [{ ...legacyTask, level }] }]), /difficulty/);
}
console.log('Project difficulty passed: legacy defaults, every level, persistence, copy/paste and invalid values.');

const migrationWeek = new Date(2026, 11, 28);
const migrated = validateProjects([legacyProject], migrationWeek);
assert.deepEqual(migrated[0].tasks[0].weekDays, { '2026-12-28': [0] });
const reopened = validateProjects(JSON.parse(JSON.stringify(migrated)), new Date(2027, 0, 4));
assert.deepEqual(plannerTasks(reopened, new Date(2027, 0, 4)), [], 'Reload must not move legacy assignments to a new week');
assert.equal(plannerTasks(reopened, migrationWeek).length, 1);
for (const weekDays of [null, [], { '2026-12-29': [0] }, { '2026-12-28': [7] }, { 'bad': [] }]) {
  assert.throws(() => validateProjects([{ ...legacyProject, tasks: [{ ...legacyTask, weekDays }] }]), /week/i);
}
console.log('Week-specific assignments passed: no recurrence, separate weeks, persistence and legacy migration.');

// Run the real Project UI to verify that weekday clicks use the Planner's selected week.
const fs = require('node:fs');
const vm = require('node:vm');
const projectModel = require('../src/projects-model.js');
class Element {
  constructor(tag = 'div') { this.tag = tag; this.children = []; this.dataset = {}; this.events = {}; this.className = ''; this.classList = { toggle() {} }; }
  append(...nodes) { this.children.push(...nodes); }
  replaceChildren(...nodes) { this.children = nodes; }
  setAttribute() {}
  addEventListener(name, listener) { this.events[name] = listener; }
  descendants() { return this.children.filter(child => child instanceof Element).flatMap(child => [child, ...child.descendants()]); }
  querySelector(selector) { return this.descendants().find(child => selector.startsWith('.') ? child.className === selector.slice(1) : child.tag === selector); }
  focus() { this.focused = true; }
}
function mountProjects(savedProjects, initialWeek) {
  const elements = new Map();
  const element = id => { if (!elements.has(id)) elements.set(id, new Element()); return elements.get(id); };
  const state = { saved: JSON.stringify(savedProjects), week: initialWeek, failedWrite: false };
  const window = { ProjectPlan: projectModel, PlannerWorkspace: { getSelectedWeek: () => state.week } };
  const context = vm.createContext({ window, Event,
    localStorage: { getItem: () => state.saved, setItem: (key, value) => { if (state.failedWrite) throw Error('full'); state.saved = value; } },
    document: { getElementById: element, createElement: tag => new Element(tag), querySelector: element, addEventListener() {}, dispatchEvent() {} },
    requestAnimationFrame: callback => callback(),
  });
  vm.runInContext(fs.readFileSync(require('node:path').join(__dirname, '../src/projects.js'), 'utf8'), context);
  return { state, window, element, picker: () => element('project-list').descendants().find(item => item.className === 'project-weekdays') };
}
const uiProject = { ...newProject('Selected week'), tasks: [{ ...newTask('Only this week'), weekDays: { '2026-12-28': [0] } }] };
const ui = mountProjects([uiProject], new Date(2027, 0, 4));
const weekdayInput = day => ui.picker().children[day + 1].children[0];
assert.equal(weekdayInput(0).checked, false);
assert(ui.element('project-schedule-week').textContent.includes('Jan 4, 2027'));
weekdayInput(1).checked = true;
weekdayInput(1).events.change();
assert.deepEqual(JSON.parse(ui.state.saved)[0].tasks[0].weekDays, { '2026-12-28': [0], '2027-01-04': [1] });
assert.deepEqual(Array.from(ui.window.ProjectWorkspace.getTasksForWeek(new Date(2027, 0, 4)), task => task.dateStr), ['2027-01-05']);
assert.equal(ui.window.ProjectWorkspace.getTasksForWeek(new Date(2027, 0, 11)).length, 0);
ui.state.week = new Date(2026, 11, 28);
ui.element('.nav-item[data-view="project"]').events.click();
assert.equal(weekdayInput(0).checked, true);
assert.equal(weekdayInput(1).checked, false);
assert(ui.window.ProjectWorkspace.unassignDay(uiProject.id, uiProject.tasks[0].id, 1, '2027-01-05'));
assert.equal(ui.window.ProjectWorkspace.getTasksForWeek(new Date(2027, 0, 4)).length, 0);
assert.equal(ui.window.ProjectWorkspace.getTasksForWeek(new Date(2026, 11, 28)).length, 1);
const beforeFailure = ui.state.saved;
ui.state.failedWrite = true;
weekdayInput(2).checked = true;
weekdayInput(2).events.change();
assert.equal(ui.state.saved, beforeFailure);
assert.equal(weekdayInput(2).checked, false);
const legacyUI = mountProjects([legacyProject], new Date(2027, 0, 4));
assert.deepEqual(JSON.parse(legacyUI.state.saved)[0].tasks[0].weekDays, { [projectModel.weekStart()]: [0] });
assert.equal(legacyUI.window.ProjectWorkspace.getTasksForWeek(new Date(2027, 0, 4)).length, 0);
assert.deepEqual(projectModel.allPlannerTasks([uiProject]).map(task => task.dateStr), ['2026-12-28']);
console.log('Project UI passed: selected-week assignment, switching weeks, per-date unassign, failed-write rollback and persisted migration.');

// Dropping a linked reminder adds only the target date, including across years.
const dragUI = mountProjects([uiProject], new Date(2026, 11, 28));
assert.equal(typeof dragUI.window.ProjectWorkspace.assignDay, 'function');
const assign = date => dragUI.window.ProjectWorkspace.assignDay(uiProject.id, uiProject.tasks[0].id, date);
assert(assign('2027-01-10'));
assert(assign('2027-01-10')); // Repeated drops do not duplicate an occurrence.
assert.deepEqual(JSON.parse(dragUI.state.saved)[0].tasks[0].weekDays,
  { '2026-12-28': [0], '2027-01-04': [6] });
const dropSaved = dragUI.state.saved;
assert.equal(assign('2027-02-30'), false);
assert.equal(dragUI.window.ProjectWorkspace.assignDay('missing', 'missing', '2027-01-11'), false);
dragUI.state.failedWrite = true;
assert.equal(assign('2027-01-11'), false);
assert.equal(dragUI.state.saved, dropSaved);
assert.equal(dragUI.window.ProjectWorkspace.getTasksForWeek(new Date(2027, 0, 11)).length, 0);
dragUI.state.failedWrite = false;
dragUI.window.ProjectWorkspace.reload();
assert.deepEqual(Array.from(dragUI.window.ProjectWorkspace.getTasksForWeek(new Date(2027, 0, 4)), task => task.dateStr), ['2027-01-10']);
const excludedUI = mountProjects([{ ...uiProject, assignFrom: '2026-12-28', dueDate: '2027-01-10',
  tasks: [{ ...uiProject.tasks[0], days: [0], excludedWeeks: ['2026-12-28'] }] }], new Date(2026, 11, 28));
assert(excludedUI.window.ProjectWorkspace.assignDay(uiProject.id, uiProject.tasks[0].id, '2026-12-30'));
assert.deepEqual(Array.from(excludedUI.window.ProjectWorkspace.getTasksForWeek(new Date(2026, 11, 28)), task => task.dateStr), ['2026-12-30']);
assert.deepEqual(JSON.parse(excludedUI.state.saved)[0].tasks[0].days, [0]); // Preserve the range's weekday pattern.
console.log('Reminder assignment passed: exact date, duplicate drops, year boundary, persistence, exclusions, range pattern and failed-write rollback.');

// Editing a reminder changes its source task across every assigned week.
const editUI = mountProjects([{ ...uiProject, tasks: [{ ...uiProject.tasks[0], completed: true,
  weekDays: { '2026-12-28': [0, 2], '2027-01-04': [6] } }] }], new Date(2026, 11, 28));
assert.equal(typeof editUI.window.ProjectWorkspace.editTask, 'function', 'Reminders need a source-task edit API');
const editTask = (title, level) => editUI.window.ProjectWorkspace.editTask(uiProject.id, uiProject.tasks[0].id, title, level);
assert(editTask('  Revised task  ', 'hard'));
const editedTask = JSON.parse(editUI.state.saved)[0].tasks[0];
assert.equal(editedTask.title, 'Revised task');
assert.equal(editedTask.level, 'hard');
assert.equal(editedTask.completed, true);
assert.deepEqual(editedTask.weekDays, { '2026-12-28': [0, 2], '2027-01-04': [6] });
for (const week of [new Date(2026, 11, 28), new Date(2027, 0, 4)]) {
  assert(editUI.window.ProjectWorkspace.getTasksForWeek(week).every(task => task.title === 'Revised task' && task.level === 'hard'));
}
const savedEdit = editUI.state.saved;
for (const [title, level] of [[' ', 'easy'], ['x'.repeat(501), 'easy'], ['Title', 'unknown']]) {
  assert.equal(editTask(title, level), false);
  assert.equal(editUI.state.saved, savedEdit);
}
assert.equal(editUI.window.ProjectWorkspace.editTask('missing', 'missing', 'Title', 'easy'), false);
editUI.state.failedWrite = true;
assert.equal(editTask('Unsaved', 'easy'), false);
assert.equal(editUI.state.saved, savedEdit);
assert.equal(editUI.window.ProjectWorkspace.getTasksForWeek(new Date(2026, 11, 28))[0].title, 'Revised task');
editUI.state.failedWrite = false;
editUI.window.ProjectWorkspace.reload();
assert.equal(editUI.window.ProjectWorkspace.getTasksForWeek(new Date(2027, 0, 4))[0].level, 'hard');
console.log('Reminder editing passed: source title/difficulty, all weeks, metadata preserved, validation, persistence and failed-write rollback.');

const deleteUI = mountProjects([uiProject], new Date(2026, 11, 28));
const beforeDelete = deleteUI.state.saved;
const deleteTask = () => deleteUI.window.ProjectWorkspace.deleteTask(uiProject.id, uiProject.tasks[0].id);
assert.equal(deleteUI.window.ProjectWorkspace.deleteTask('missing', 'missing'), false);
deleteUI.state.failedWrite = true;
assert.equal(deleteTask(), false);
assert.equal(deleteUI.state.saved, beforeDelete);
assert.equal(deleteUI.window.ProjectWorkspace.getTasksForWeek(new Date(2026, 11, 28)).length, 1);
assert.equal(deleteUI.element('project-undo').hidden, true);
deleteUI.state.failedWrite = false;
assert.equal(deleteTask(), true);
assert.equal(JSON.parse(deleteUI.state.saved)[0].tasks.length, 0);
assert.equal(deleteUI.window.ProjectWorkspace.getTasksForWeek(new Date(2026, 11, 28)).length, 0);
assert.equal(deleteUI.element('project-undo').hidden, false);
deleteUI.element('project-undo').events.click();
assert.equal(deleteUI.state.saved, beforeDelete);
console.log('Reminder deletion passed: source removal, missing task, failed-write rollback and Project Undo.');

// A date range repeats only the selected weekdays, including partial boundary weeks.
assert.equal(typeof projectModel.assignDateRange, 'function', 'Project needs a bounded date-range assignment');
const rangeProject = { ...newProject('Long plan'), tasks: [{ ...newTask('Study'), days: [0, 2, 6], weekDays: { '2026-11-02': [1] } }] };
const rangeBefore = JSON.stringify(rangeProject);
const ranged = projectModel.assignDateRange(rangeProject, '2026-12-30', '2027-01-10');
assert.equal(JSON.stringify(rangeProject), rangeBefore);
assert.equal(ranged.assignFrom, '2026-12-30');
assert.equal(ranged.dueDate, '2027-01-10');
assert.deepEqual(projectModel.allPlannerTasks([ranged]).map(task => task.dateStr),
  ['2026-11-03', '2026-12-30', '2027-01-03', '2027-01-04', '2027-01-06', '2027-01-10']);
assert.equal(plannerTasks([ranged], new Date(2027, 0, 11)).length, 0);
const reloadedRange = validateProjects(JSON.parse(JSON.stringify([ranged])))[0];
assert.equal(reloadedRange.assignFrom, '2026-12-30');
assert.deepEqual(projectModel.allPlannerTasks([reloadedRange]), projectModel.allPlannerTasks([ranged]));
const shortened = projectModel.assignDateRange(reloadedRange, '2027-01-04', '2027-01-04');
assert.deepEqual(projectModel.allPlannerTasks([shortened]).map(task => task.dateStr), ['2026-11-03', '2027-01-04']);
const yearProject = { ...newProject('Year'), tasks: [{ ...newTask('Every day'), days: [0, 1, 2, 3, 4, 5, 6], weekDays: {} }] };
assert.equal(projectModel.allPlannerTasks([projectModel.assignDateRange(yearProject, '2028-01-01', '2028-12-31')]).length, 366);
for (const [from, to] of [['', '2027-01-10'], ['2027-01-10', ''], ['2027-01-10', '2027-01-04'], ['2027-02-29', '2027-03-01']]) {
  assert.throws(() => projectModel.assignDateRange(rangeProject, from, to), /date/i);
}
assert.throws(() => validateProjects([{ ...ranged, assignFrom: '2027-02-30' }]), /date/i);
assert.throws(() => validateProjects([{ ...ranged, dueDate: '2026-01-01' }]), /date/i);
console.log('Date range model passed: selected weekdays, inclusive bounds, partial weeks, years, leap day, persistence and editing.');

const rangeUI = mountProjects([{ ...rangeProject, tasks: [{ ...rangeProject.tasks[0], days: [1],
  weekDays: { '2026-11-02': [1], '2026-12-28': [0, 2, 6] } }] }], new Date(2026, 11, 28));
const rangeControl = className => rangeUI.element('project-list').descendants().find(item => item.className === className);
assert(rangeControl('project-assign-from'), 'Due date must offer Assign from day');
assert(rangeControl('project-assign-to'), 'Due date must offer To day');
rangeControl('project-assign-from').value = '2026-12-30';
rangeControl('project-assign-to').value = '2027-01-10';
rangeControl('project-date-picker').events.submit({ preventDefault() {} });
assert.equal(JSON.parse(rangeUI.state.saved)[0].assignFrom, '2026-12-30');
assert.equal(JSON.parse(rangeUI.state.saved)[0].dueDate, '2027-01-10');
assert.equal(rangeUI.window.ProjectWorkspace.getTasksForWeek(new Date(2027, 0, 4)).length, 3);
const rangeWeekday = day => rangeUI.picker().children[day + 1].children[0];
rangeWeekday(2).checked = false;
rangeWeekday(2).events.change();
assert.deepEqual(Array.from(rangeUI.window.ProjectWorkspace.getTasksForWeek(new Date(2027, 0, 4)), task => task.dateStr), ['2027-01-04', '2027-01-10']);
assert.equal(rangeUI.window.ProjectWorkspace.getTasksForWeek(new Date(2026, 11, 28)).length, 2);
assert(rangeUI.window.ProjectWorkspace.unassignDay(rangeProject.id, rangeProject.tasks[0].id, 0, '2027-01-04'));
assert.deepEqual(JSON.parse(rangeUI.state.saved)[0].tasks[0].days, [0, 6], 'Unassigning one occurrence must preserve the range weekday pattern');
const savedRange = rangeUI.state.saved;
rangeControl('project-assign-from').value = '2027-01-11';
rangeControl('project-assign-to').value = '2027-01-10';
rangeControl('project-date-picker').events.submit({ preventDefault() {} });
assert.equal(rangeUI.state.saved, savedRange);
assert(rangeControl('project-range-error').textContent);
rangeUI.state.failedWrite = true;
rangeControl('project-assign-from').value = '2027-01-01';
rangeControl('project-assign-to').value = '2027-01-31';
rangeControl('project-date-picker').events.submit({ preventDefault() {} });
assert.equal(rangeUI.state.saved, savedRange);
assert.equal(rangeUI.window.ProjectWorkspace.getTasksForWeek(new Date(2027, 0, 11)).length, 0);
console.log('Date range UI passed: two date inputs, apply, range weekdays, per-date exceptions, validation and failed-write rollback.');

const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const groups = require('../src/planner-groups-model.js');
const projects = require('../src/projects-model.js');
const navigation = require('../src/week-navigation.js');
const actions = require('../src/archive-actions-model.js');
const today = '2026-11-25';
const task = (id, dateStr, completed = false) => ({ id, title: id, dateStr, completed, level: 'medium' });
const planned = [task('done', '2026-11-23', true), task('pending', '2026-11-24'), task('later', '2026-11-27'),
  task('past-done', '2026-11-16', true), task('past-1', '2026-11-17'), task('past-2', '2026-11-18'),
  task('future', '2026-12-01'), { id: 'template', title: 'Backlog', isTemplate: true },
  task('invalid', '2026-02-30'), task('blank', ''), { ...task('untitled', '2026-11-23'), title: ' ' }];
const before = JSON.stringify(planned);
const weeks = groups.archiveWeeks(planned, today);
assert.deepEqual(weeks.map(week => week.startDate), ['2026-11-30', '2026-11-23', '2026-11-16']);
assert.deepEqual(weeks.map(week => week.state), ['upcoming', 'current', 'past']);
assert.equal(weeks[1].count, 1);
assert.equal(weeks[1].total, 3);
assert.equal(weeks[1].days[0].tasks[0].id, 'done');
assert.equal(weeks[2].percentage, 33);
assert.equal(Number.isInteger(weeks[2].percentage), true);
assert.equal(JSON.stringify(planned), before);
assert.deepEqual(groups.archiveWeeks([], today), []);
assert.deepEqual(groups.archiveWeeks(planned.slice(7), today), []);
assert.equal(groups.archiveWeeks([task('unfinished', '2026-11-16')], today)[0].percentage, 0);
assert.equal(groups.archiveWeeks([task('finished', '2026-11-16', true)], today)[0].percentage, 100);
assert.equal(groups.archiveWeeks([task('1', '2026-11-16', true), task('2', '2026-11-16', true), task('3', '2026-11-16')], today)[0].percentage, 67);
// Work completed later remains in the week it was planned, with the full denominator.
const late = { ...task('late', '2026-11-16', true), completedOn: '2026-11-25' };
assert.equal(groups.archiveWeeks([late], today)[0].startDate, '2026-11-16');
const yearBoundary = groups.archiveWeeks([task('dec', '2026-12-31'), task('jan', '2027-01-01', true)], '2027-01-04')[0];
assert.equal(yearBoundary.startDate, '2026-12-28');
assert.equal(yearBoundary.endDate, '2027-01-03');
assert.equal(yearBoundary.percentage, 50);
assert.equal(yearBoundary.year, '2026');
assert.equal(groups.archiveWeeks([task('leap', '2028-02-29', true)], '2028-03-06')[0].percentage, 100);
const project = { ...projects.newProject('Learn'), tasks: [
  { ...projects.newTask('English'), days: [0, 1, 2], weekDays: { '2026-11-23': [0, 1, 2] }, completed: true },
  { ...projects.newTask('Germany'), days: [0, 1, 2], weekDays: { '2026-11-23': [0, 1, 2] }, completed: false },
] };
const currentProjects = projects.plannerTasks([project], new Date(2026, 10, 23));
const current = groups.archiveWeeks(currentProjects, today);
assert.equal(current[0].total, 6);
assert.equal(current[0].count, 3);
const history = current.flatMap(week => week.days.flatMap(day => day.tasks));
const historyBefore = JSON.stringify(history);
// Current-week removals are reflected immediately; snapshots do not create phantom weeks.
assert.deepEqual(groups.archiveWeeks([], today, history), []);
project.tasks = [];
const afterRollover = groups.archiveWeeks(projects.plannerTasks([project], new Date(2026, 10, 30)), '2026-11-30', history);
assert.equal(afterRollover[0].state, 'past');
assert.equal(afterRollover[0].total, 6);
assert.equal(afterRollover[0].percentage, 50);
assert.equal(JSON.stringify(history), historyBefore);
const savedPast = [task('late-edit', '2026-11-16')];
const updatedPast = groups.archiveWeeks([{ ...savedPast[0], completed: true }], today, savedPast);
assert.equal(updatedPast[0].total, 1);
assert.equal(updatedPast[0].percentage, 100);
assert.equal(groups.archiveWeeks([], today, [task('future-snapshot', '2026-12-01')]).length, 0);
console.log('Archive model passed: only nonempty scheduled weeks, complete denominators, integer percentages (0–100), Projects, snapshots, rollover, late completions and year/leap boundaries.');

// Render the actual Archive script without touching user storage.
class Element {
  constructor(tag = 'div') { this.tag = tag; this.children = []; this.dataset = {}; this.attributes = {}; this.listeners = {}; this.hidden = false; }
  showModal() { this.open = true; }
  close() { this.open = false; }
  focus() {}
  select() {}
  append(...nodes) { this.children.push(...nodes); }
  replaceChildren(...nodes) { this.children = nodes; this.textContent = ''; }
  setAttribute(key, value) { this.attributes[key] = value; }
  addEventListener(key, value) { this.listeners[key] = value; }
  querySelectorAll() { return this.children.filter(child => child.tag === 'details' && child.open); }
}
const elements = {};
const element = id => elements[id] ||= new Element();
const data = new Map();
const listeners = {};
let reference = new Date(2026, 10, 25, 12);
let failedWrite = false;
let failOnceKey = '';
let writes = 0;
const renderProject = { ...projects.newProject('Render project'), tasks: [
  { ...projects.newTask('Project task'), days: [0, 2], weekDays: { '2026-11-23': [0, 2] }, completed: false },
] };
data.set('ocean_projects', JSON.stringify([renderProject]));
data.set('ocean_tasks', JSON.stringify([task('past', '2026-11-16', true), task('scheduled', '2026-11-25', true), task('future', '2027-07-12')]));
const context = vm.createContext({
  navigator: { clipboard: { writeText: async value => { context.copiedText = value; } } },
  window: { ArchiveActions: actions, ProjectWorkspace: { reload: () => listeners['project-plan-changed']() }, PlannerGroups: { ...groups, reminderDefaults: filter => groups.reminderDefaults(filter, reference) }, ProjectPlan: projects,
    WeekNavigation: { describeWeek: offset => navigation.describeWeek(offset, reference) }, addEventListener: () => {} },
  localStorage: { getItem: key => data.get(key) ?? null, removeItem: key => data.delete(key), setItem: (key, value) => { if (key === failOnceKey) { failOnceKey = ''; throw new Error('write failed'); } if (failedWrite) throw new Error('full'); data.set(key, value); writes++; } },
  document: { getElementById: element, createElement: tag => new Element(tag),
    querySelector: selector => element(selector), addEventListener: (key, value) => { listeners[key] = value; } },
});
vm.runInContext(fs.readFileSync(require('node:path').join(__dirname, '../src/archive.js'), 'utf8'), context);
const rows = () => elements['archive-weeks'].children.filter(child => child.tag === 'details');
const markup = row => row.children[0].innerHTML;
assert.equal(rows().length, 3);
assert.equal(elements['archive-total'].textContent, '3 WEEKS');
assert(markup(rows()[0]).includes('UPCOMING'));
assert(markup(rows()[0]).includes('PLANNED'));
assert(markup(rows()[1]).includes('1<span>/3</span>'));
assert(markup(rows()[1]).includes('THIS WEEK'));
assert(markup(rows()[2]).includes('100%'));
assert(markup(rows()[2]).includes('PAST WEEK'));
assert(rows().every(row => row.open === false));
assert.equal(elements['archive-empty'].hidden, true);
// Clear all requires the exact typed word and never modifies source/history data.
const clearSources = ['ocean_tasks', 'ocean_projects', 'ocean_archive_tasks'].map(key => data.get(key));
const event = { preventDefault() {}, stopPropagation() {} };
elements['archive-clear-all'].listeners.click();
assert.equal(elements['archive-dialog'].open, true);
assert.equal(elements['archive-action-apply'].disabled, true);
elements['archive-confirm-input'].value = 'Confirm';
elements['archive-confirm-input'].listeners.input();
assert.equal(elements['archive-action-apply'].disabled, true);
elements['archive-action-form'].listeners.submit(event);
assert.equal(rows().length, 3);
elements['archive-confirm-input'].value = 'Comfirm';
elements['archive-confirm-input'].listeners.input();
assert.equal(elements['archive-action-apply'].disabled, false);
elements['archive-action-form'].listeners.submit(event);
assert.equal(rows().length, 0);
assert.equal(elements['archive-total'].textContent, '0 WEEKS');
assert.equal(elements['archive-restore'].hidden, false);
assert.deepEqual(['ocean_tasks', 'ocean_projects', 'ocean_archive_tasks'].map(key => data.get(key)), clearSources);
listeners['planner-tasks-changed']();
assert.equal(rows().length, 0); // Hidden weeks stay cleared after a rerender.
elements['archive-restore'].listeners.click();
assert.equal(rows().length, 3);
assert.equal(elements['archive-restore'].hidden, true);
assert(markup(rows()[1]).includes('is-day-incomplete'));
assert(markup(rows()[2]).includes('is-day-complete'));
// A partial write failure rolls all source keys back and leaves the warning open.
const sourceKeys = ['ocean_tasks', 'ocean_projects', 'ocean_archive_tasks', 'ocean_archive_undo'];
const beforeFailedDelete = sourceKeys.map(key => data.get(key));
rows()[1].children[0].children[0].children[1].listeners.click(event);
failOnceKey = 'ocean_archive_undo';
elements['archive-action-form'].listeners.submit(event);
assert.deepEqual(sourceKeys.map(key => data.get(key)), beforeFailedDelete);
assert.equal(elements['archive-dialog'].open, true);
assert(elements['archive-action-error'].textContent.includes('Could not save'));
elements['archive-action-cancel'].listeners.click();
// Per-week cancellation does nothing; deletion removes only the selected week and Undo restores it.
const currentRow = rows()[1];
const rowActions = currentRow.children[0].children[0];
rowActions.children[1].listeners.click(event);
assert(elements['archive-dialog-description'].textContent.includes('3 scheduled tasks'));
elements['archive-action-cancel'].listeners.click();
assert.deepEqual(['ocean_tasks', 'ocean_projects', 'ocean_archive_tasks'].map(key => data.get(key)), clearSources);
rowActions.children[1].listeners.click(event);
elements['archive-action-form'].listeners.submit(event);
assert.equal(rows().length, 2);
assert.equal(elements['archive-undo'].hidden, false);
assert(actions.validateUndo(JSON.parse(data.get('ocean_archive_undo'))).actionId);
assert(JSON.parse(data.get('ocean_tasks')).find(task => task.id === 'scheduled').archiveDeletedBy);
assert.equal(projects.plannerTasks(JSON.parse(data.get('ocean_projects')), new Date(2026, 10, 23)).length, 0);
assert.equal(projects.plannerTasks(JSON.parse(data.get('ocean_projects')), new Date(2026, 10, 30)).length, 0);
assert.equal(JSON.parse(data.get('ocean_archive_tasks')).filter(task => task.archiveDeletedBy).length, 3);
elements['archive-undo'].listeners.click();
assert.equal(rows().length, 3);
assert.equal(elements['archive-undo'].hidden, true);
assert(!JSON.parse(data.get('ocean_tasks')).find(task => task.id === 'scheduled').archiveDeletedBy);
assert.equal(projects.plannerTasks(JSON.parse(data.get('ocean_projects')), new Date(2026, 10, 23)).length, 2);
// Copy produces a reusable Project plan, without toggling the week open.
const copied = actions.copyWeekPlan(groups.archiveWeeks(currentProjects, today)[0]);
assert.equal(copied.format, 'ocean-project-plan');
const importedCopy = projects.importPlan(JSON.stringify(copied));
assert.equal(importedCopy[0].tasks.length, 2);
assert.deepEqual(importedCopy[0].tasks[0].days, [0, 1, 2]);
assert(importedCopy[0].tasks.every(task => !task.completed));
console.log('Archive actions passed: exact Comfirm gate, cancellation, non-destructive Clear all, restore, full week deletion, other-week isolation, Undo and reusable copied plans.');
const saved = data.get('ocean_archive_tasks');
const writeCount = writes;
rows()[1].open = true;
listeners['planner-tasks-changed']();
assert.equal(writes, writeCount);
assert.equal(rows()[1].open, true);
// Project updates refresh current progress without losing history.
renderProject.tasks[0].completed = true;
data.set('ocean_projects', JSON.stringify([renderProject]));
listeners['project-plan-changed']();
assert(markup(rows()[1]).includes('3<span>/3</span>'));
reference = new Date(2026, 10, 30, 12);
listeners['planner-tasks-changed']();
assert(rows().some(row => markup(row).includes('Nov 23') && markup(row).includes('100%')));
// A failed read/write offers retry without replacing saved history.
const historySaved = data.get('ocean_archive_tasks');
data.set('ocean_tasks', '{');
listeners['planner-tasks-changed']();
assert.equal(data.get('ocean_archive_tasks'), historySaved);
assert.equal(rows().length, 0);
assert.equal(elements['archive-status'].children[0].textContent, 'Try again');
data.set('ocean_tasks', '[]');
data.set('ocean_projects', '[]');
data.delete('ocean_archive_tasks');
listeners['planner-tasks-changed']();
assert.equal(rows().length, 0);
assert.equal(elements['archive-empty'].hidden, false);
failedWrite = true;
data.set('ocean_tasks', JSON.stringify([task('write-fail', '2026-11-30')]));
listeners['planner-tasks-changed']();
assert.equal(data.has('ocean_archive_tasks'), false);
assert.equal(elements['archive-status'].children[0].textContent, 'Try again');
assert(saved);
console.log('Archive view passed: current ratios, past percentages, upcoming totals, collapsed rows, live Project updates, saved history, preserved expansion, empty state and storage failures.');

// Daily bars show completed / planned, independent of other days' workloads.
failedWrite = false;
reference = new Date(2026, 10, 25, 12);
data.delete('ocean_archive_tasks');
for (const [completed, expectedFill] of [[0, 0], [1, 100 / 3], [2, 200 / 3], [3, 100], [0, 0]]) {
  const dailyTasks = [0, 1, 2].map(index => task('daily-' + index, '2026-11-23', index < completed));
  const busyDay = [0, 1, 2, 3, 4, 5].map(index => task('busy-' + index, '2026-11-24', true));
  data.set('ocean_tasks', JSON.stringify([...dailyTasks, ...busyDay]));
  listeners['planner-tasks-changed']();
  const bars = [...markup(rows()[0]).matchAll(/title="([^"]+)"\><i class="([^"]*)" style="([^"]+)"/g)];
  assert.equal(bars.length, 7);
  assert.equal(bars[0][1], 'Mon: ' + completed + '/3 done');
  assert.equal(bars[0][2].includes('is-day-complete'), completed === 3);
  assert.equal(bars[0][2].includes('is-day-incomplete'), completed < 3);
  const fill = /--bar-fill:([\d.]+)%/.exec(bars[0][3]);
  assert(fill, 'Daily bar must expose its completion percentage');
  assert(Math.abs(Number(fill[1]) - expectedFill) < 0.001, completed + '/3 fill');
  assert(bars[0][3].includes('--bar-height:40px'), '100% has the same height for every planned day');
  assert(bars[1][3].includes('--bar-fill:100%'));
  assert(bars[2][3].includes('--bar-fill:0%'));
  assert(!bars[2][2].includes('is-day-complete'), 'An empty day is not completed');
}
console.log('Daily completion bars passed: empty, 0/3, 1/3, 2/3, 3/3, unchecking and independent daily totals.');

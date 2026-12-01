const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const { plannerTasks, newProject, newTask } = require('../src/projects-model.js');
const groups = require('../src/planner-groups-model.js');
const navigation = require('../src/week-navigation.js');
const source = fs.readFileSync(require('node:path').join(__dirname, '../src/app.js'), 'utf8');
const extract = (name) => {
  const start = source.indexOf('  function ' + name + '(');
  assert(start >= 0, name);
  return source.slice(start, source.indexOf('\n  }', start) + 4);
};
let reference = new Date(2026, 10, 25, 12);
class TestDate extends Date { constructor(...args) { super(...(args.length ? args : [reference.getTime()])); } }
const project = newProject('Study');
project.tasks.push({ ...newTask('English'), level: 'hard', days: [0, 2, 6], weekDays: { '2026-11-23': [0, 2, 6] } },
  { ...newTask('Not scheduled'), days: [] }, { ...newTask(''), days: [0, 2, 6] });
const stored = [{ id: 'local', title: 'Local task', level: 'easy', dateStr: '2026-11-25', completed: false }];
const counts = Object.fromEntries(groups.DEFAULT_FILTERS.map(filter => [filter, {}]));
let renders = 0;
const context = vm.createContext({
  Date: TestDate,
  window: { PlannerGroups: groups, WeekNavigation: {
    describeWeek: offset => navigation.describeWeek(offset, reference),
  }, ProjectWorkspace: { getTasksForWeek: monday => plannerTasks([project], monday) } },
  loadTasks: () => stored,
  document: { querySelector: selector => counts[selector.match(/data-filter="(.*?)"/)[1]] },
  plannerGroupList: { querySelectorAll: () => [] },
  renderReminderTasks: () => { renders++; },
});
vm.runInContext(['toDateString', 'loadLibraryTasks', 'updateCategoryCounts'].map(extract).join('\n'), context);
const readCounts = () => {
  context.updateCategoryCounts();
  return Object.fromEntries(Object.entries(counts).map(([key, element]) => [key, Number(element.textContent)]));
};
const before = JSON.stringify({ project, stored });
assert.deepEqual(readCounts(), { overdue: 1, today: 2, important: 1, upcoming: 1, completed: 0 });
assert.equal(context.loadLibraryTasks().length, 4);
readCounts();
assert.equal(JSON.stringify({ project, stored }), before);
assert.equal(stored.length, 1); // Derived project tasks never become duplicate stored records.
project.tasks[0].level = 'easy';
assert.equal(readCounts().important, 0);
project.tasks[0].completed = true;
assert.deepEqual(readCounts(), { overdue: 0, today: 1, important: 0, upcoming: 0, completed: 1 });
project.tasks[0].completed = false;
project.tasks[0].days = [6];
project.tasks[0].weekDays['2026-11-23'] = [6];
assert.deepEqual(readCounts(), { overdue: 0, today: 1, important: 0, upcoming: 1, completed: 0 });
// A new week must not invent new Project assignments.
reference = new Date(2026, 11, 30, 12);
assert.equal(context.loadLibraryTasks().find(task => task.projectId), undefined);
assert.deepEqual(readCounts(), { overdue: 1, today: 0, important: 0, upcoming: 0, completed: 0 });
reference = new Date(2027, 0, 4, 12);
assert.equal(context.loadLibraryTasks().find(task => task.projectId), undefined);
project.tasks = [];
assert.equal(context.loadLibraryTasks().length, 1);
assert.equal(readCounts().upcoming, 0);
// Startup before projects.js initializes still counts normal Planner tasks.
delete context.window.ProjectWorkspace;
assert.equal(context.loadLibraryTasks().length, 1);
assert.equal(readCounts().overdue, 1);
assert(renders > 0);
console.log('Project Reminders passed: shared counts, mixed tasks, live difficulty/completion/unassign/delete, no copies, startup and week/year rollover.');

// Repeated dates become one reminder per source task in each status.
const recurringProject = { ...newProject('Learn'), tasks: [
  { ...newTask('Germany'), level: 'hard', days: [0, 1, 2, 3, 4, 5, 6], weekDays: { '2026-11-23': [0, 1, 2, 3, 4, 5, 6] } },
] };
const instances = plannerTasks([recurringProject], new Date(2026, 10, 23));
const snapshot = JSON.stringify(instances);
const today = '2026-11-25';
for (const filter of ['overdue', 'today', 'important', 'upcoming']) {
  const entries = groups.libraryTasks(instances, filter, '', today);
  assert.equal(entries.length, 1, filter);
  assert(groups.matchesLibrary(entries[0], filter, '', today));
}
assert.equal(groups.libraryTasks(instances, 'upcoming', '', today)[0].dateStr, '2026-11-26');
assert.equal(groups.libraryTasks(instances.map(task => ({ ...task, completed: true })), 'completed', '', today).length, 1);
assert.equal(JSON.stringify(instances), snapshot);
assert.equal(instances.length, 7); // Planner keeps every scheduled day.
assert.equal(groups.tasksForDate(instances, '2026-11-26', today).length, 1);
const first = instances[0];
const separateTasks = [
  first,
  { ...first, id: 'another-date', dateStr: '2026-11-24' },
  { ...first, id: 'another-task', projectTaskId: 'another-task' },
  { ...first, id: 'another-project', projectId: 'another-project' },
  { id: 'local-one', title: first.title, dateStr: first.dateStr, level: 'hard' },
  { id: 'local-two', title: first.title, dateStr: first.dateStr, level: 'hard' },
];
assert.equal(groups.libraryTasks(separateTasks, 'important', '', today).length, 5);
assert.equal(groups.libraryTasks(instances.map(task => ({ ...task, groupIds: ['study'] })), '', 'study', today).length, 1);
console.log('Reminder deduplication passed: one row/count per project task per status, matching date navigation, independent tasks preserved and daily Planner unchanged.');

assert.deepEqual(groups.libraryTasks(instances, 'upcoming', '', today)[0].reminderDates,
  ['2026-11-26', '2026-11-27', '2026-11-28', '2026-11-29']);
assert.deepEqual(groups.libraryTasks(instances, 'overdue', '', today)[0].reminderDates,
  ['2026-11-23', '2026-11-24']);
assert.deepEqual(groups.libraryTasks(instances, 'today', '', today)[0].reminderDates, [today]);
assert.equal(groups.libraryTasks(instances, 'important', '', today)[0].reminderDates.length, 7);
assert.equal(groups.libraryTasks([first, first], 'important', '', today)[0].reminderDates.length, 1);
assert.equal(JSON.stringify(instances), snapshot);
console.log('Grouped weekday labels passed: all matching days retained, no duplicate dates and no mutation of Planner instances.');

// Disclosure state is separate for each status/group and survives task-list rerenders.
const expandedReminderGroups = new Set();
let activeTab = 'reminder';
const disclosure = vm.createContext({ expandedReminderGroups, document: {
  querySelector: () => ({ dataset: { tab: activeTab } }),
} });
vm.runInContext(extract('setReminderGroupExpanded'), disclosure);
assert.equal(expandedReminderGroups.size, 0);
disclosure.setReminderGroupExpanded('overdue');
assert.equal(expandedReminderGroups.size, 1);
disclosure.setReminderGroupExpanded('today');
assert.equal(expandedReminderGroups.size, 2);
disclosure.setReminderGroupExpanded('overdue');
assert.equal(expandedReminderGroups.size, 1);
disclosure.setReminderGroupExpanded('', 'today', true);
assert.equal(expandedReminderGroups.size, 2); // A group ID can match a built-in status name.
disclosure.setReminderGroupExpanded('today', '', true);
assert.equal(expandedReminderGroups.size, 2); // Add task opens an already open group without closing it.
activeTab = 'backlog';
disclosure.setReminderGroupExpanded('today');
assert.equal(expandedReminderGroups.size, 2);
activeTab = 'reminder';
disclosure.setReminderGroupExpanded('', 'today', false);
assert.equal(expandedReminderGroups.size, 1);
console.log('Reminder disclosures passed: collapsed defaults, independent groups, open/close, Add task and Backlog isolation.');

// Exercise the actual reminder buttons and pointer/keyboard drop handlers.
class Element {
  constructor() {
    this.children = []; this.dataset = {}; this.events = {}; this.attributes = {}; this.style = {}; this.className = '';
    this.classList = { add: name => { this.className += ' ' + name; },
      remove: name => { this.className = this.className.split(' ').filter(value => value !== name).join(' '); } };
  }
  matches(selector) {
    return selector.split(',').some(part => {
      part = part.trim();
      if (part.startsWith('[data-reminder-drop-')) return this.dataset['reminderDrop' + part.slice(20, -1).replace(/^./, c => c.toUpperCase())] !== undefined;
      const [name] = part.slice(1).split('[');
      return this.className.split(' ').includes(name) && (!part.includes('aria-pressed') || this.attributes['aria-pressed'] === 'true');
    });
  }
  descendants() { return this.children.filter(child => child instanceof Element).flatMap(child => [child, ...child.descendants()]); }
  querySelectorAll(selector) { return this.descendants().filter(child => child.matches(selector)); }
  querySelector(selector) { return this.querySelectorAll(selector)[0]; }
  closest(selector) { return this.matches(selector) ? this : this.parent?.closest(selector); }
  append(...children) { children.forEach(child => { this.children.push(child); if (child instanceof Element) child.parent = this; }); }
  after(child) { child.parent = this.parent; this.parent.children.splice(this.parent.children.indexOf(this) + 1, 0, child); }
  remove() { if (this.parent) this.parent.children.splice(this.parent.children.indexOf(this), 1); }
  setAttribute(key, value) { this.attributes[key] = value; }
  removeAttribute(key) { delete this.attributes[key]; }
  addEventListener(name, listener) { this.events[name] = listener; }
  insertAdjacentHTML() {}
  setPointerCapture() {}
}
const body = new Element();
const statusRow = new Element(); statusRow.className = 'planner-status-item'; statusRow.dataset.reminderDropFilter = 'upcoming';
const filter = new Element(); filter.className = 'filter-item'; filter.dataset.filter = 'upcoming';
const label = new Element(); label.className = 'filter-label'; label.textContent = 'Upcoming';
filter.append(label); statusRow.append(filter); body.append(statusRow);
const dateTarget = new Element(); dateTarget.dataset.reminderDropDate = '2027-01-05'; body.append(dateTarget);
const pointerTarget = new Element(); dateTarget.append(pointerTarget);
const linkedTask = instances[4];
let localTasks = [{ id: 'drag-local', title: 'Local', dateStr: '2026-11-27', completed: false }];
let localWrites = 0, linkedWrites = [], focusedDates = [], hit = pointerTarget, canSave = true;
const documentEvents = {};
const dragContext = vm.createContext({
  Date: TestDate, Math, Set, expandedReminderGroups: new Set(), hiddenPlannerFilters: [], filterItems: [filter],
  pickedReminderTaskId: '', reminderDrag: null, reminderCreator: null, plannerGroups: [], plannerGroupList: new Element(), plannerGroupError: {}, weekOffset: 0,
  window: { PlannerGroups: groups, ProjectWorkspace: { assignDay: (...args) => { linkedWrites.push(args); return canSave; } } },
  loadTasks: () => localTasks, loadLibraryTasks: () => [...localTasks, linkedTask], toDateString: () => today,
  saveTasks: tasks => { localTasks = tasks; localWrites++; return true; },
  renderLevelBadge: () => '', setFocusedPlannerDay: date => focusedDates.push(date), renderWeekTimeline() {},
  document: { body, createElement: () => new Element(), querySelector: () => ({ dataset: { tab: 'reminder' } }),
    querySelectorAll: selector => body.querySelectorAll(selector), elementFromPoint: () => hit,
    addEventListener: (name, listener) => { documentEvents[name] = listener; } },
});
const handlers = source.slice(source.indexOf('  const reminderDropSelector ='), source.indexOf('  function initializePlannerStatusControls('));
vm.runInContext(extract('renderReminderTasks') + '\n' + handlers, dragContext);
const taskHandle = id => body.querySelectorAll('.planner-reminder-task').find(handle => handle.dataset.taskId === id);
const pointer = { button: 0, pointerId: 1, clientX: 0, clientY: 0 };
const drag = handle => {
  assert.equal(typeof handle.events.pointerdown, 'function', 'Project reminders must support dragging');
  handle.events.pointerdown(pointer);
  documentEvents.pointermove({ ...pointer, clientX: 30 });
  documentEvents.pointerup({ ...pointer, clientX: 30 });
};
dragContext.renderReminderTasks();
assert.equal(body.querySelectorAll('.planner-reminder-edit').length, 2, 'Both local and Project reminders need an Edit button');
assert.equal(body.querySelectorAll('.planner-reminder-delete').length, 2, 'Both local and Project reminders need a Delete button');
let linkedHandle = taskHandle(linkedTask.id);
drag(linkedHandle);
assert.deepEqual(linkedWrites, [[linkedTask.projectId, linkedTask.projectTaskId, '2027-01-05']]);
assert.equal(localWrites, 0, 'Project drops must not write derived copies to ocean_tasks');
assert.deepEqual(focusedDates, ['2027-01-05']);
linkedHandle.events.click({}); // The click after a drag must not navigate back to its old date.
assert.deepEqual(focusedDates, ['2027-01-05']);
assert.equal(body.querySelectorAll('.planner-task-drag-ghost').length, 0);
linkedHandle.events.pointerdown(pointer); documentEvents.pointerup(pointer); linkedHandle.events.click({});
assert.equal(focusedDates.at(-1), linkedTask.dateStr, 'A regular click still opens the existing occurrence');
focusedDates = [];
linkedHandle.events.keydown({ key: 'Enter', preventDefault() {}, stopPropagation() {} });
documentEvents.keydown({ key: 'Enter', target: dateTarget, preventDefault() {}, stopPropagation() {} });
assert.equal(linkedWrites.length, 2);
assert.deepEqual(focusedDates, ['2027-01-05']);
canSave = false; focusedDates = [];
drag(taskHandle(linkedTask.id));
assert.equal(focusedDates.length, 0);
assert(dragContext.plannerGroupError.textContent);
hit = statusRow;
drag(taskHandle(linkedTask.id));
assert.equal(linkedWrites.length, 3, 'Project drops onto reminder groups are ignored');
hit = pointerTarget;
drag(taskHandle('drag-local'));
assert.equal(localTasks[0].dateStr, '2027-01-05');
assert.equal(localWrites, 1);
assert.equal(dragContext.plannerGroupError.textContent, '');
console.log('Reminder drag/drop passed: linked and local tasks, exact target, keyboard, click suppression, cleanup, invalid targets and save failures.');

const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const navigation = require('../src/week-navigation.js');
const groups = require('../src/planner-groups-model.js');
const source = fs.readFileSync(require('node:path').join(__dirname, '../src/app.js'), 'utf8');
const extract = (name) => {
  const start = source.indexOf('  function ' + name + '(');
  assert(start >= 0, name);
  return source.slice(start, source.indexOf('\n  }', start) + 4);
};

// Exercise the real view functions without writing to a user's saved notes or tasks.
class Element {
  constructor(tag = 'div') {
    this.tag = tag; this.children = []; this.dataset = {}; this.attributes = {};
    this.events = {}; this.classes = new Set(); this.hidden = false; this.style = {};
    this.classList = { add: c => this.classes.add(c), remove: c => this.classes.delete(c),
      contains: c => this.classes.has(c), toggle: (c, on) => on ? this.classes.add(c) : this.classes.delete(c) };
  }
  set className(value) { this.classes = new Set(value.split(' ')); }
  get className() { return [...this.classes].join(' '); }
  set innerHTML(value) { this.markup = value; this.replaceChildren(); }
  get innerHTML() { return this.markup || ''; }
  get firstElementChild() { return this.children[0]; }
  remove() { if (this.parent) this.parent.children.splice(this.parent.children.indexOf(this), 1); this.parent = null; }
  append(...nodes) { nodes.forEach(node => { node.remove(); this.children.push(node); node.parent = this; }); }
  appendChild(node) { this.append(node); return node; }
  prepend(node) { node.remove(); this.children.unshift(node); node.parent = this; }
  after(node) { node.remove(); this.parent.children.splice(this.parent.children.indexOf(this) + 1, 0, node); node.parent = this.parent; }
  replaceChildren(...nodes) { [...this.children].forEach(node => node.remove()); this.append(...nodes); }
  setAttribute(name, value) { this.attributes[name] = value; }
  addEventListener(name, callback) { this.events[name] = callback; }
  focus() { this.focused = true; }
  scrollIntoView() { this.scrolled = true; }
  getBoundingClientRect() { return this.rect || { top: 0, bottom: 0 }; }
  descendants() { return this.children.flatMap(c => [c, ...c.descendants()]); }
  querySelector(selector) {
    const all = this.descendants();
    if (selector.startsWith('[data-month-offset=')) return all.find(c => c.dataset.monthOffset === selector.split('"')[1]);
    if (selector.startsWith('.')) {
      const found = all.find(c => c.classes.has(selector.slice(1)));
      if (found) return found;
      if (this.classes.has('task-card')) {
        const control = new Element('button'); control.className = selector.slice(1); this.append(control); return control;
      }
    }
    return all.find(c => c.tag === selector) || null;
  }
}
const reference = new Date(2026, 10, 24, 12);
class TestDate extends Date { constructor(...args) { super(...(args.length ? args : [reference.getTime()])); } }
const ids = {};
const element = id => ids[id] ||= new Element();
const view = new Element(); view.className = 'planner-view active';
const panel = new Element(); panel.scrollTop = 40;
const monthView = element('planner-month-view');
const monthGrid = element('planner-month-grid'); monthView.append(monthGrid);
const weekList = element('timeline-week-list');
view.append(monthView, weekList);
Object.defineProperty(panel, 'scrollHeight', { get() {
  return 200 + monthGrid.children.filter(c => c.dataset.monthOffset !== undefined).length * 500;
} });
const pills = ['timeline', 'calendar'].map(mode => { const pill = new Element('button'); pill.dataset.mode = mode; return pill; });
const sampleTasks = [
  { id: 'a', dateStr: '2026-11-24', title: 'First task', level: 'easy', completed: false },
  { id: 'b', dateStr: '2026-11-24', title: 'Done task', level: 'hard', completed: true },
  { id: 'template', title: 'Reusable task', isTemplate: true },
];
const context = vm.createContext({
  Date: TestDate, weekListEl: weekList, monthLabelEl: element('timeline-month-label'), currentWeekLabelEl: element('current-week-label'),
  prevWeekBtn: element('prev-week-btn'), nextWeekBtn: element('next-week-btn'), todayBtn: element('today-btn'),
  monthControls: element('planner-month-controls'), monthSelect: element('planner-month-select'), yearInput: element('planner-year-input'), monthView, monthGrid,
  weekOffset: 0, focusedPlannerDate: '', plannerMode: 'timeline', monthOffset: 0,
  calendarStartOffset: null, calendarEndOffset: null, calendarJumpPending: true,
  DAY_TITLES: ['Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday', 'Sunday'],
  window: { PlannerGroups: groups, WeekNavigation: {
    describeWeek: (offset, date = reference) => navigation.describeWeek(offset, date),
    describeMonth: offset => navigation.describeMonth(offset, reference),
  } },
  document: { createElement: tag => new Element(tag), getElementById: element,
    querySelector: selector => selector === '.panel' ? panel : view, querySelectorAll: () => pills },
  loadTasks: () => sampleTasks, renderLevelBadge: () => '<span>dots</span>', escapeHtml: value => value,
  requestAnimationFrame: callback => callback(), selectedPlannerGroup: '', store: { get: () => '', set: () => {} },
});
vm.runInContext(['toDateString', 'isSameDate', 'setFocusedPlannerDay', 'renderMonthCalendar', 'calendarMonthElement',
  'calendarOffsetBounds', 'extendCalendar', 'renderCalendarMonths', 'renderWeekTimeline', 'setPlannerMode', 'syncCalendarHeader'].map(extract).join('\n'), context);
context.renderWeekTimeline();
assert.equal(weekList.children.length, 7);
assert(!weekList.classes.has('has-focused-day'));
assert.equal(ids['planner-week-summary'].textContent, '2 tasks planned · 1 completed');
// Timeline starts folded, opens one day, and folds again from its date or row background.
const openDays = () => weekList.children.filter(row => !row.querySelector('.day-content').hidden);
const day = date => weekList.children.find(row => row.dataset.date === date);
const backgroundClick = () => ({ target: { closest: () => null } });
assert.equal(openDays().length, 0);
day('2026-11-23').querySelector('.day-meta').events.click();
assert.equal(openDays().length, 1);
assert.equal(openDays()[0].dataset.date, '2026-11-23');
day('2026-11-24').querySelector('.day-meta').events.click();
assert.equal(openDays().length, 1);
assert.equal(openDays()[0].dataset.date, '2026-11-24');
day('2026-11-24').querySelector('.day-meta').events.click();
assert.equal(openDays().length, 0);
assert.equal(day('2026-11-24').querySelector('.day-meta').focused, true);
day('2026-11-24').events.click(backgroundClick());
assert.equal(openDays().length, 1);
day('2026-11-24').events.click({ target: { closest: () => ({}) } });
assert.equal(openDays().length, 1); // Task controls do not collapse the day.
day('2026-11-24').events.click(backgroundClick());
assert.equal(openDays().length, 0);
let row = day('2026-11-25');
row.events.keydown({ target: row, key: ' ', repeat: false, preventDefault() {} });
assert.equal(openDays().length, 1);
row = day('2026-11-25');
row.events.keydown({ target: row, key: 'Enter', repeat: true, preventDefault() {} });
assert.equal(openDays().length, 1);
row.events.keydown({ target: row, key: 'Enter', repeat: false, preventDefault() {} });
assert.equal(openDays().length, 0);
assert.equal(ids['planner-show-all'].textContent, 'Close details');
console.log('Timeline disclosure passed: collapsed defaults, one day at a time, repeat-click collapse, row/date targets, keyboard and task-control isolation.');
context.setFocusedPlannerDay('2026-11-24');
assert(weekList.classes.has('has-focused-day'));
assert.equal(weekList.children.filter(row => row.classes.has('is-focused')).length, 1);
assert.equal(weekList.children.find(row => row.dataset.date === '2026-11-24').querySelector('.day-meta').attributes['aria-expanded'], 'true');
context.setFocusedPlannerDay();
assert(!weekList.classes.has('has-focused-day'));
context.plannerMode = 'calendar'; context.renderWeekTimeline();
assert.equal(monthGrid.children.length, 2);
assert.equal(monthGrid.children[0].dataset.monthOffset, '0');
assert.equal(monthGrid.children[1].dataset.monthOffset, '1');
assert.equal(monthGrid.children[0].querySelector('.month-grid').children.length, 42);
context.extendCalendar(1); context.extendCalendar(1);
assert.equal(context.calendarEndOffset, 3);
assert.equal(monthGrid.children.length, 4);
const topBefore = panel.scrollTop;
context.extendCalendar(-1);
assert.equal(context.calendarStartOffset, -1);
assert.equal(monthGrid.children[0].dataset.monthOffset, '-1');
assert.equal(panel.scrollTop, topBefore + 500);
const calendarDay = date => monthGrid.descendants().find(cell => cell.classes.has('month-day') && cell.dataset.reminderDropDate === date);
const originalTaskCount = sampleTasks.length;
for (let index = 0; index < 8; index++) sampleTasks.push({ id: 'extra-' + index, dateStr: '2026-11-24', title: 'Extra task ' + index, level: 'medium', completed: false });
context.renderWeekTimeline();
calendarDay('2026-11-24').events.click();
assert.equal(openDays().length, 1);
assert.equal(day('2026-11-24').querySelector('.task-items-list').children.length, 10, 'Full details must not truncate tasks to the calendar preview');
assert(weekList.parent.classes.has('month-grid'), 'Full day details open directly inside the calendar week');
const detailIndex = weekList.parent.children.indexOf(weekList);
assert.equal(weekList.parent.children[detailIndex - 1].dataset.reminderDropDate, '2026-11-29');
assert.equal(calendarDay('2026-11-24').attributes['aria-expanded'], 'true');
calendarDay('2026-11-24').events.click();
assert.equal(weekList.hidden, true, 'Clicking the selected calendar day again closes its tasks');
assert.equal(calendarDay('2026-11-24').attributes['aria-expanded'], 'false');
sampleTasks.splice(originalTaskCount);
calendarDay('2026-12-05').events.click();
assert.equal(context.monthOffset, 1);
assert(weekList.parent.classes.has('month-grid'));
assert.equal(weekList.hidden, false);
assert(weekList.children.find(row => row.dataset.date === '2026-12-05').classes.has('is-focused'));
context.setFocusedPlannerDay();
assert.equal(weekList.hidden, true);
assert.equal(weekList.parent, view);
assert.equal(monthGrid.children.filter(c => c.dataset.monthOffset !== undefined).length, 5);
context.monthOffset = 2; context.calendarJumpPending = true; context.renderWeekTimeline();
assert.equal(monthGrid.children[0].attributes['aria-label'], 'January 2027');
assert.equal(monthGrid.children[1].attributes['aria-label'], 'February 2027');
panel.scrollTop = 1500;
context.setPlannerMode('timeline');
assert.equal(panel.scrollTop, 0);
assert.equal(context.focusedPlannerDate, '');
assert.equal(monthView.hidden, true);
assert.equal(weekList.hidden, false);
assert.equal(pills[0].attributes['aria-pressed'], 'true');
assert.equal(pills[1].attributes['aria-pressed'], 'false');
panel.scrollTop = 800;
context.setPlannerMode('calendar');
assert.equal(panel.scrollTop, 0);
assert.equal(monthView.hidden, false);
assert.equal(pills[1].attributes['aria-pressed'], 'true');
assert.equal(pills[0].attributes['aria-pressed'], 'false');
context.monthOffset = 0;
context.calendarJumpPending = true;
context.renderWeekTimeline();
context.extendCalendar(1);
panel.rect = { top: 30, bottom: 1030 };
const november = monthGrid.children[0];
const december = monthGrid.children[1];
const january = monthGrid.children[2];
november.firstElementChild.rect = { top: -900 };
december.firstElementChild.rect = { top: -280 };
january.firstElementChild.rect = { top: 530 };
panel.scrollTop = 1234;
context.syncCalendarHeader();
assert.equal(context.monthOffset, 2);
assert.equal(ids['timeline-month-label'].textContent, 'January 2027');
assert.equal(ids['planner-month-select'].value, '0');
assert.equal(ids['planner-year-input'].value, '2027');
assert.equal(panel.scrollTop, 1234);
assert.equal(monthGrid.children[2], january);
assert.equal(monthGrid.children.length, 3);
assert.equal(ids['today-btn'].disabled, false);
january.firstElementChild.rect = { top: 531 };
context.syncCalendarHeader();
assert.equal(ids['timeline-month-label'].textContent, 'December 2026');
assert.equal(ids['planner-month-select'].value, '11');
assert.equal(ids['planner-year-input'].value, '2026');
november.firstElementChild.rect = { top: 170 };
december.firstElementChild.rect = { top: 531 };
context.syncCalendarHeader();
assert.equal(context.monthOffset, 0);
assert.equal(ids['timeline-month-label'].textContent, 'November 2026');
assert.equal(ids['planner-week-summary'].textContent, '2 tasks planned · 1 completed');
assert.equal(ids['today-btn'].disabled, true);
// A month below the app midpoint must not change the header yet.
december.firstElementChild.rect = { top: 530 };
context.syncCalendarHeader();
assert.equal(ids['timeline-month-label'].textContent, 'December 2026');
// Use the actual panel height, including when the app is resized.
panel.rect = { top: 30, bottom: 830 };
context.syncCalendarHeader();
assert.equal(ids['timeline-month-label'].textContent, 'November 2026');
context.setPlannerMode('timeline');
const timelineHeading = ids['timeline-month-label'].textContent;
context.syncCalendarHeader();
assert.equal(ids['timeline-month-label'].textContent, timelineHeading);
console.log('Planner view checks passed: vertical days, open/close details, continuous months, stable scroll and cross-year navigation.');
console.log('Calendar header checks passed: month heading crosses app midpoint, reverse scrolling, resized app, cross-year counts, stable content and Timeline isolation.');

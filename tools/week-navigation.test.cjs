const assert = require('node:assert/strict');
const { describeWeek } = require('../src/week-navigation.js');
const today = new Date(2026, 10, 23, 15, 30);
const current = describeWeek(0, today);
assert.equal(current.label, 'This week');
assert.equal(current.range, 'Nov 23 – Nov 29');
assert.equal(current.isCurrent, true);
assert.equal(current.monday.getDay(), 1);
assert.equal(current.sunday.getDay(), 0);
assert.equal(today.getHours(), 15);
assert.equal(describeWeek(1, today).label, 'Next week');
assert.equal(describeWeek(1, today).range, 'Nov 30 – Dec 06');
assert.equal(describeWeek(1, today).isCurrent, false);
assert.equal(describeWeek(2, today).label, 'In 2 weeks');
assert.equal(describeWeek(2, today).range, 'Dec 07 – Dec 13');
assert.equal(describeWeek(-1, today).label, 'Last week');
assert.equal(describeWeek(-1, today).range, 'Nov 16 – Nov 22');
assert.equal(describeWeek(-2, today).label, '2 weeks ago');
assert.equal(describeWeek(0, new Date(2026, 10, 29)).range, 'Nov 23 – Nov 29');
const newYear = describeWeek(1, new Date(2026, 11, 21));
assert.equal(newYear.range, 'Dec 28 – Jan 03');
assert.match(newYear.accessibleLabel, /2026.*2027/);
assert.equal(describeWeek(0, new Date(2024, 1, 29)).range, 'Feb 26 – Mar 03');
console.log('Week navigation checks passed: current, future, past, Sunday, leap day and year boundaries.');

const { describeMonth } = require('../src/week-navigation.js');
const november = describeMonth(0, today);
assert.equal(november.label, 'November 2026');
assert.equal(november.first.getDate(), 1);
assert.equal(november.last.getDate(), 30);
assert.equal(november.days[0].getDay(), 1);
assert.equal(november.days.at(-1).getDay(), 0);
assert.equal(november.days.length, 42);
assert.equal(november.days.filter(date => date.getMonth() === 10).length, 30);
assert.equal(november.isCurrent, true);
assert.equal(describeMonth(1, today).isCurrent, false);
assert.equal(describeMonth(1, new Date(2026, 11, 15)).label, 'January 2027');
assert.equal(describeMonth(-1, new Date(2026, 0, 15)).label, 'December 2025');
assert.equal(describeMonth(0, new Date(2024, 1, 15)).last.getDate(), 29);
assert.equal(describeMonth(0, new Date(2000, 1, 15)).last.getDate(), 29);
assert.equal(describeMonth(0, new Date(1900, 1, 15)).last.getDate(), 28);
for (const year of [1, 4, 99, 100, 400, 1900, 2000, 2024, 2026, 2100, 9999]) {
  for (const month of [0, 1, 11]) {
    const offset = (year - today.getFullYear()) * 12 + month - today.getMonth();
    const calendar = describeMonth(offset, today);
    assert.equal(calendar.year, year);
    assert.equal(calendar.month, month);
    assert.equal(calendar.days[0].getDay(), 1);
    assert.equal(calendar.days.at(-1).getDay(), 0);
    assert.equal(calendar.days.filter(date => date.getMonth() === month && date.getFullYear() === year).length, calendar.last.getDate());
    assert(calendar.days.length >= 28 && calendar.days.length <= 42);
    assert(calendar.mondays.every(date => date.getDay() === 1));
  }
}
assert.equal(today.getDate(), 23);
console.log('Month calendar checks passed: Monday-first weeks, every date, leap years, month/year changes and years 1–9999.');

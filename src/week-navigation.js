((root) => {
  'use strict';
  function describeWeek(offset, reference = new Date()) {
    const monday = new Date(reference);
    monday.setDate(monday.getDate() - (monday.getDay() + 6) % 7 + offset * 7);
    monday.setHours(0, 0, 0, 0);
    const sunday = new Date(monday);
    sunday.setDate(monday.getDate() + 6);
    let label = 'This week';
    if (offset === 1) label = 'Next week';
    else if (offset > 1) label = 'In ' + offset + ' weeks';
    else if (offset === -1) label = 'Last week';
    else if (offset < -1) label = Math.abs(offset) + ' weeks ago';
    const shortDate = (date) => date.toLocaleString('en-US', { month: 'short' }) + ' ' + String(date.getDate()).padStart(2, '0');
    const longDate = (date) => date.toLocaleDateString('en-US', { month: 'long', day: 'numeric', year: 'numeric' });
    return {
      monday, sunday, label, isCurrent: offset === 0,
      range: shortDate(monday) + ' – ' + shortDate(sunday),
      accessibleLabel: label + ': ' + longDate(monday) + ' to ' + longDate(sunday),
    };
  }
  function describeMonth(offset, reference = new Date()) {
    const first = new Date(reference);
    first.setDate(1);
    first.setMonth(first.getMonth() + offset);
    first.setHours(0, 0, 0, 0);
    const last = new Date(first);
    last.setMonth(last.getMonth() + 1, 0);
    const start = new Date(first);
    const leading = (first.getDay() + 6) % 7;
    start.setDate(1 - leading);
    const length = Math.ceil((leading + last.getDate()) / 7) * 7;
    const days = Array.from({ length }, (_, index) => {
      const date = new Date(start);
      date.setDate(start.getDate() + index);
      return date;
    });
    return { first, last, days, mondays: days.filter((_, index) => index % 7 === 0),
      year: first.getFullYear(), month: first.getMonth(),
      label: first.toLocaleDateString('en-US', { month: 'long', year: 'numeric' }),
      isCurrent: first.getFullYear() === reference.getFullYear() && first.getMonth() === reference.getMonth() };
  }
  if (typeof module !== 'undefined' && module.exports) module.exports = { describeWeek, describeMonth };
  else root.WeekNavigation = { describeWeek, describeMonth };
})(typeof window === 'undefined' ? globalThis : window);

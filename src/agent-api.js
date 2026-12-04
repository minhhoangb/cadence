((root) => {
  'use strict';
  const commonJS = typeof module !== 'undefined' && module.exports;
  const G = commonJS ? require('./planner-groups-model.js') : root.PlannerGroups;
  const P = commonJS ? require('./projects-model.js') : root.ProjectPlan;
  const N = commonJS ? require('./notes-model.js') : root.QuickNotes;
  const F = commonJS ? require('./finance-agent.js') : root.CadenceFinanceAgent;
  const catalog = {
    'tasks.list': ['date', 'query', 'completed', 'limit', 'offset', 'fields'],
    'tasks.get': ['id'],
    'tasks.groups.list': ['limit', 'offset', 'fields'],
    'tasks.create': ['title', 'date', 'level', 'important', 'groupIds'],
    'tasks.update': ['id', 'ifRevision', 'title', 'date', 'level', 'completed', 'important', 'groupIds'],
    'projects.list': ['query', 'limit', 'offset', 'fields'],
    'projects.get': ['id'],
    'projects.create': ['title', 'assignFrom', 'dueDate'],
    'projects.update': ['id', 'ifRevision', 'title', 'assignFrom', 'dueDate'],
    'projects.tasks.list': ['projectId', 'query', 'completed', 'limit', 'offset', 'fields'],
    'projects.tasks.create': ['projectId', 'title', 'level', 'dates', 'days'],
    'projects.tasks.update': ['projectId', 'id', 'ifRevision', 'title', 'level', 'completed', 'dates', 'days'],
    'notes.list': ['groupId', 'query', 'limit', 'offset', 'fields'],
    'notes.get': ['id'],
    'notes.create': ['title', 'content', 'groupId'],
    'notes.update': ['id', 'ifRevision', 'title', 'content', 'groupId'],
    'notes.groups.list': ['limit', 'offset', 'fields'],
    'notes.groups.create': ['name'],
    'agenda': ['from', 'to', 'query', 'completed', 'limit', 'offset', 'fields'],
  };
  function error(code, message) { throw Object.assign(new Error(message), { code }); }
  function text(value, name, max = 500, empty = false) {
    if (typeof value !== 'string' || value.length > max || (!empty && !value.trim())) error('invalid_params', name + ' must be text' + (empty ? '.' : ' with content.'));
    return empty ? value : value.trim();
  }
  function date(value, empty = true) {
    if (empty && value === '') return value;
    if (typeof value !== 'string' || !/^\d{4}-\d{2}-\d{2}$/.test(value) || !Number.isFinite(Date.parse(value)) || new Date(value).toISOString().slice(0, 10) !== value) error('invalid_params', 'Use a valid YYYY-MM-DD date.');
    return value;
  }
  function find(items, id, name = 'Item') {
    text(id, 'id');
    const item = items.find(item => item.id === id);
    if (!item) error('not_found', name + ' not found.');
    return item;
  }
  function projectSummary(p) { return { id: p.id, title: p.title, assignFrom: p.assignFrom, dueDate: p.dueDate, taskCount: p.tasks.length }; }
  function taskSummary(t) {
    return { id: t.id, title: t.title, date: t.dateStr || '', level: t.level || 'medium', completed: !!t.completed, important: !!t.important, groupIds: t.groupIds || (t.groupId ? [t.groupId] : []) };
  }
  function projectTaskSummary(t) { return { id: t.id, title: t.title, level: t.level, completed: t.completed, days: t.days, assignmentCount: Object.values(t.weekDays || {}).reduce((total, days) => total + days.length, 0) }; }
  function noteSummary(n) { return { id: n.id, title: n.title, groupId: n.groupId, updatedAt: n.updatedAt }; }
  function page(items, params, revision) {
    const limit = params.limit ?? 20, offset = params.offset ?? 0;
    if (!Number.isInteger(limit) || limit < 1 || limit > 100 || !Number.isInteger(offset) || offset < 0) error('invalid_params', 'limit must be 1–100; offset must be nonnegative.');
    let rows = items.slice(offset, offset + limit);
    if (params.fields !== undefined) {
      const available = new Set(items.flatMap(item => Object.keys(item)));
      if (!Array.isArray(params.fields) || !params.fields.length || params.fields.some(key => typeof key !== 'string' || !available.has(key)) && items.length) error('invalid_params', 'Unknown result field.');
      rows = rows.map(item => Object.fromEntries(params.fields.map(key => [key, item[key]])));
    }
    return { ...(revision ? { revision } : {}), items: rows, total: items.length, ...(offset + limit < items.length ? { nextOffset: offset + limit } : {}) };
  }
  function createAgent(adapters) {
    Object.assign(catalog, F?.catalog);
    const revisions = {};
    function read(domain) {
      let value;
      try { value = structuredClone(adapters[domain].read()); }
      catch (cause) { error(typeof cause.code === 'string' ? cause.code : 'storage_error', cause.message || 'Could not read workspace storage.'); }
      const raw = JSON.stringify(value);
      if (revisions[domain]?.raw !== raw) revisions[domain] = { raw, revision: crypto.randomUUID() };
      return { value, revision: revisions[domain].revision };
    }
    function write(domain, value, params, updating) {
      if (adapters[domain].busy?.()) error('busy', 'Finish the open editor or drag before changing this workspace.');
      const previous = read(domain);
      if (updating && params.ifRevision !== previous.revision) error('conflict', 'Read this workspace again and use its latest ifRevision.');
      if (!adapters[domain].write(value)) error('save_failed', 'Changes were not saved. Keep the input and try again after checking the app.');
      return read(domain).revision;
    }
    function execute(method, params = {}) {
      if (method === 'help') {
        if (params.method) {
          if (!Object.hasOwn(catalog, params.method)) error('method_not_found', 'Unknown method.');
          if (Object.hasOwn(F?.catalog || {}, params.method)) return F.help(params.method);
          return { method: params.method, params: catalog[params.method] };
        }
        return { methods: Object.keys(catalog), usage: 'node tools/cadence-agent.cjs METHOD --key value; workspace updates require their own --ifRevision; Finance mutations require --expectedDatabaseEpoch, numeric --ifRevision and stable --requestId from a native read' };
      }
      if (!Object.hasOwn(catalog, method)) error('method_not_found', 'Unknown method. Use help.');
      if (method.startsWith('finance.')) {
        F.validate(method, params);
        if (!adapters.finance?.execute) error('native_unavailable', 'Finance requires the Cadence desktop app.');
        return adapters.finance.execute(method, params);
      }
      if (!params || typeof params !== 'object' || Array.isArray(params) || Object.keys(params).some(key => !catalog[method].includes(key))) error('invalid_params', 'Unknown parameter. Use help --method ' + method + '.');
      for (const key of ['completed', 'important']) if (params[key] !== undefined && typeof params[key] !== 'boolean') error('invalid_params', key + ' must be boolean.');
      if (params.level !== undefined && !['easy', 'medium', 'hard'].includes(params.level)) error('invalid_params', 'level must be easy, medium or hard.');
      if (params.title !== undefined) text(params.title, 'title', method.startsWith('notes.') ? 200 : 500);
      if (params.query !== undefined) text(params.query, 'query', 500, true);
      if (params.date !== undefined) date(params.date);
      const matches = item => (!params.query || N.searchText(item.title).includes(N.searchText(params.query))) && (params.completed === undefined || !!item.completed === params.completed);
      if (method === 'agenda') {
        const from = date(params.from ?? G.reminderDefaults('today').dateStr, false), to = date(params.to ?? from, false);
        if (from > to || (Date.parse(to) - Date.parse(from)) / 86400000 > 366) error('invalid_params', 'Choose an ordered date range of at most 366 days.');
        const tasks = read('tasks'), projects = read('projects');
        const items = tasks.value.filter(t => !t.isTemplate && !t.archiveDeletedBy).map(t => ({ ...taskSummary(t), source: 'tasks' }))
          .concat(P.allPlannerTasks(projects.value).map(t => ({ id: t.projectTaskId, projectId: t.projectId, title: t.title, date: t.dateStr, level: t.level, completed: t.completed, source: 'projects' })))
          .filter(t => t.date >= from && t.date <= to && matches(t)).sort((a, b) => a.date.localeCompare(b.date));
        return { ...page(items, params), revisions: { tasks: tasks.revision, projects: projects.revision } };
      }
      const domain = method.split('.')[0];
      const { value, revision } = read(domain);
      const updating = method.endsWith('.update');
      if (method === 'tasks.groups.list') return page(adapters.tasks.groups(), params);
      if (method === 'tasks.list') return page(value.filter(t => matches(t) && (params.date === undefined || t.dateStr === date(params.date))).map(taskSummary), params, revision);
      if (method === 'tasks.get') return { revision, item: taskSummary(find(value, params.id)) };
      if (domain === 'tasks') {
        let item = updating ? find(value, params.id) : { id: crypto.randomUUID(), title: text(params.title, 'title'), dateStr: G.reminderDefaults('today').dateStr, level: 'medium', completed: false, isTemplate: false };
        item = { ...item };
        for (const key of ['title', 'level', 'important']) if (params[key] !== undefined) item[key] = key === 'title' ? params.title.trim() : params[key];
        if (params.date !== undefined) { item.dateStr = date(params.date); item.isTemplate = !item.dateStr; }
        if (params.groupIds !== undefined) {
          if (!Array.isArray(params.groupIds) || params.groupIds.length > 30 || params.groupIds.some(id => typeof id !== 'string' || !id)) error('invalid_params', 'groupIds must be an array of group IDs.');
          if (params.groupIds.some(id => !adapters.tasks.groups().some(group => group.id === id))) error('invalid_params', 'Task group not found.');
          item.groupIds = [...new Set(params.groupIds)];
          delete item.groupId;
        }
        if (params.completed !== undefined) item = G.setCompleted(item, params.completed);
        const next = updating ? value.map(t => t.id === item.id ? item : t) : [...value, item];
        return { revision: write(domain, next, params, updating), item: taskSummary(item) };
      }
      if (method === 'projects.list') return page(value.filter(matches).map(projectSummary), params, revision);
      if (method === 'projects.get') return { revision, item: find(value, params.id, 'Project') };
      if (domain === 'projects') {
        const taskMethod = method.startsWith('projects.tasks.');
        let project = taskMethod ? find(value, params.projectId, 'Project') : updating ? find(value, params.id, 'Project') : P.newProject(text(params.title, 'title'));
        project = structuredClone(project);
        if (method === 'projects.tasks.list') return page(project.tasks.filter(matches).map(projectTaskSummary), params, revision);
        let item;
        if (taskMethod) {
          item = updating ? find(project.tasks, params.id, 'Task') : { ...P.newTask(text(params.title, 'title')), weekDays: {} };
          item = { ...item };
          for (const key of ['title', 'level', 'completed']) if (params[key] !== undefined) item[key] = key === 'title' ? params.title.trim() : params[key];
          if (params.days !== undefined) {
            if (!Array.isArray(params.days) || params.days.length > 7 || params.days.some(d => !Number.isInteger(d) || d < 0 || d > 6)) error('invalid_params', 'days must contain weekdays 0 (Mon) through 6 (Sun).');
            item.days = [...new Set(params.days)];
            if (project.assignFrom) item = P.assignDateRange({ ...project, tasks: [item] }, project.assignFrom, project.dueDate).tasks[0];
            else item.weekDays = { ...item.weekDays, [P.weekStart()]: item.days };
          }
          if (params.dates !== undefined) {
            if (!Array.isArray(params.dates) || params.dates.length > 3660) error('invalid_params', 'dates must be an array of at most 3660 dates.');
            item.weekDays = {};
            for (const key of params.dates) {
              const d = new Date(date(key, false) + 'T12:00:00'), week = P.weekStart(d), day = (d.getDay() + 6) % 7;
              item.weekDays[week] = [...new Set([...(item.weekDays[week] || []), day])].sort((a, b) => a - b);
            }
            item.excludedWeeks = (item.excludedWeeks || []).filter(week => !Object.hasOwn(item.weekDays, week));
            if (!project.assignFrom) item.days = item.weekDays[P.weekStart()] || [];
          }
          project.tasks = updating ? project.tasks.map(t => t.id === item.id ? item : t) : [...project.tasks, item];
        } else {
          if (params.title !== undefined) project.title = params.title.trim();
          if (params.assignFrom !== undefined || params.dueDate !== undefined) {
            const from = params.assignFrom === undefined ? project.assignFrom : date(params.assignFrom), to = params.dueDate === undefined ? project.dueDate : date(params.dueDate);
            if (from) project = P.assignDateRange(project, from, to);
            else { project.assignFrom = ''; project.dueDate = to; }
          }
        }
        const next = P.validateProjects(value.some(p => p.id === project.id) ? value.map(p => p.id === project.id ? project : p) : [...value, project]);
        const checked = find(next, project.id);
        return { revision: write(domain, next, params, updating), item: taskMethod ? projectTaskSummary(find(checked.tasks, item.id)) : projectSummary(checked) };
      }
      if (method === 'notes.groups.list') return page(value.groups, params, revision);
      if (method === 'notes.list') return page(N.matchingNotes(value.notes, params.query || '').filter(n => !params.groupId || n.groupId === params.groupId).map(noteSummary), params, revision);
      if (method === 'notes.get') return { revision, item: find(value.notes, params.id, 'Note') };
      if (method === 'notes.groups.create') {
        const name = text(params.name, 'name', 60);
        if (value.groups.some(g => N.searchText(g.name) === N.searchText(name))) error('invalid_params', 'Group already exists.');
        const item = { id: crypto.randomUUID(), name };
        const next = N.validateBoard({ ...value, groups: [...value.groups, item] });
        return { revision: write(domain, next, params, false), item };
      }
      const now = new Date().toISOString();
      let item = updating ? find(value.notes, params.id, 'Note') : { id: crypto.randomUUID(), title: text(params.title, 'title', 200), content: '', groupId: params.groupId ?? value.groups[0]?.id, createdAt: now };
      item = { ...item, updatedAt: now };
      if (params.title !== undefined) item.title = params.title.trim();
      if (params.content !== undefined) item.content = text(params.content, 'content', 20000, true);
      if (params.groupId !== undefined) item.groupId = text(params.groupId, 'groupId');
      const next = N.validateBoard({ ...value, notes: updating ? value.notes.map(n => n.id === item.id ? item : n) : [item, ...value.notes] });
      return { revision: write(domain, next, params, updating), item: noteSummary(item) };
    }
    return { execute(method, params) {
      try { return execute(method, params); }
      catch (cause) { error(typeof cause.code === 'string' ? cause.code : 'invalid_params', cause.message || 'Invalid request.'); }
    } };
  }
  Object.assign(catalog, F?.catalog);
  const api = { createAgent, catalog };
  if (commonJS) module.exports = api;
  else root.CadenceAgent = api;
})(typeof window === 'undefined' ? globalThis : window);

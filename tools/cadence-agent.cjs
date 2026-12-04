#!/usr/bin/env node
'use strict';
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');
const net = require('node:net');
const { spawn } = require('node:child_process');
const { createAgent, catalog } = require('../src/agent-api.js');
const finance = require('../src/finance-agent.js');
const { financeRequest } = require('./finance-agent-recovery.cjs');
const MAX = 1024 * 1024;
const fail = (code, message) => Object.assign(new Error(message), { code });
function parseArgs(args) {
  const method = args[0] || 'help', params = {};
  let input;
  for (let i = 1; i < args.length; i += 2) {
    if (!/^--[a-zA-Z][a-zA-Z0-9]*$/.test(args[i]) || args[i + 1] === undefined || args[i + 1].startsWith('--')) throw fail('invalid_params', 'Each --key needs a value. Use --input for values beginning with --.');
    const key = args[i].slice(2), raw = args[i + 1];
    if (key === 'input') {
      if (input !== undefined) throw fail('invalid_params', 'Duplicate input.');
      input = raw;
      continue;
    }
    if (Object.hasOwn(params, key)) throw fail('invalid_params', 'Duplicate parameter: ' + key);
    let value = raw;
    const financeType = finance.schemas[method]?.params[key]?.replace('?', '');
    if (['completed', 'important'].includes(key) || financeType === 'boolean') {
      if (!['true', 'false'].includes(raw)) throw fail('invalid_params', key + ' must be boolean true or false.');
      value = raw === 'true';
    } else if (['limit', 'offset'].includes(key) || financeType === 'integer') {
      if (!/^-?\d+$/.test(raw) || !Number.isSafeInteger(Number(raw))) throw fail('invalid_params', key + ' must be a safe integer.');
      value = Number(raw);
    } else if (financeType === 'object') {
      try { value = JSON.parse(raw); } catch { throw fail('invalid_params', 'Expected a JSON object.'); }
    } else if (['dates', 'days', 'groupIds', 'fields'].includes(key) || financeType === 'array') {
      try { value = JSON.parse(raw); } catch { throw fail('invalid_params', key + ' must be a JSON array.'); }
      if (!Array.isArray(value)) throw fail('invalid_params', key + ' must be a JSON array.');
    }
    params[key] = value;
  }
  if (input !== undefined) {
    let raw;
    if (input !== '-' && fs.statSync(input).size > MAX) throw fail('invalid_params', 'Input exceeds 1 MiB.');
    raw = fs.readFileSync(input === '-' ? 0 : input, 'utf8').replace(/^\uFEFF/, '');
    if (Buffer.byteLength(raw) > MAX) throw fail('invalid_params', 'Input exceeds 1 MiB.');
    let value;
    try { value = JSON.parse(raw); } catch { throw fail('invalid_params', 'Input must contain valid JSON.'); }
    if (!value || Array.isArray(value) || typeof value !== 'object') throw fail('invalid_params', 'Input must be a JSON parameter object.');
    for (const [key, item] of Object.entries(value)) {
      if (Object.hasOwn(params, key)) throw fail('invalid_params', 'Duplicate parameter: ' + key);
      Object.defineProperty(params, key, { value: item, enumerable: true, configurable: true });
    }
  }
  if (method.startsWith('finance.')) finance.validate(method, params, false);
  return { method, params };
}
function discoveryFile() {
  return process.env.CADENCE_AGENT_FILE || path.join(process.env.APPDATA || path.join(os.homedir(), '.config'), 'com.personal.oceanworkspace', 'agent.json');
}
function loadEndpoint() {
  let value;
  try { value = JSON.parse(fs.readFileSync(discoveryFile(), 'utf8')); }
  catch { throw fail('unavailable', 'No agent endpoint. Build the new app, then start it.'); }
  if (value.protocol !== 1 || !Number.isInteger(value.port) || value.port < 1 || value.port > 65535 || typeof value.token !== 'string' || !value.token) throw fail('unavailable', 'Invalid agent endpoint. Restart the new app.');
  return value;
}
function launch() {
  const candidates = process.env.CADENCE_EXE ? [path.resolve(process.env.CADENCE_EXE)] : ['release', 'debug'].map(dir => path.resolve(__dirname, '../src-tauri/target', dir, 'cadence.exe'));
  const executable = candidates.filter(file => fs.existsSync(file)).sort((a, b) => fs.statSync(b).mtimeMs - fs.statSync(a).mtimeMs)[0];
  if (!executable) throw fail('unavailable', 'Build Cadence first: npm run build -- --no-bundle. Or set CADENCE_EXE to the installed executable.');
  return new Promise((resolve, reject) => {
    const child = spawn(executable, ['--hidden'], { detached: true, stdio: 'ignore', windowsHide: true });
    child.once('error', () => reject(fail('unavailable', 'Could not start Cadence. Check CADENCE_EXE.')));
    child.once('spawn', () => { child.unref(); resolve(); });
  });
}
function request(endpoint, method, params, timeout = ['finance.overview','finance.reports.get'].includes(method) ? 145000 : 25000) {
  const raw = JSON.stringify({ token: endpoint.token, method, params }) + '\n';
  if (Buffer.byteLength(raw) > MAX) return Promise.reject(fail('invalid_params', 'Request exceeds 1 MiB.'));
  return new Promise((resolve, reject) => {
    let connected = false, size = 0, buffer = '';
    const socket = net.createConnection({ host: '127.0.0.1', port: endpoint.port });
    const abort = error => { socket.destroy(); reject(error); };
    socket.setEncoding('utf8');
    socket.setTimeout(timeout, () => abort(fail('timeout', 'No response. A write may have completed; read current data before retrying.')));
    socket.once('connect', () => { connected = true; socket.write(raw); });
    socket.on('data', chunk => {
      size += Buffer.byteLength(chunk);
      if (size > 8 * MAX) return abort(fail('protocol_error', 'Response exceeds 8 MiB.'));
      buffer += chunk;
      const newline = buffer.indexOf('\n');
      if (newline < 0) return;
      try {
        const response = JSON.parse(buffer.slice(0, newline));
        if (typeof response.ok !== 'boolean') throw Error('Invalid response');
        resolve(response); socket.destroy();
      } catch { abort(fail('protocol_error', 'Invalid agent response.')); }
    });
    socket.once('error', () => abort(fail(connected ? 'connection_lost' : 'unavailable', connected ? 'Connection lost. Read current data before retrying a write.' : 'App is not listening. Start the newly built app; quit older versions first.')));
    socket.once('end', () => { if (!buffer.includes('\n')) abort(fail('connection_lost', 'Incomplete response. Read current data before retrying a write.')); });
  });
}
async function waitForEndpoint() {
  const deadline = Date.now() + 12000;
  while (Date.now() < deadline) {
    try {
      const endpoint = loadEndpoint();
      const response = await request(endpoint, 'status', {}, 1000);
      if (response.ok) return endpoint;
    } catch { /* Startup discovery only; no mutation is retried. */ }
    await new Promise(resolve => setTimeout(resolve, 200));
  }
  throw fail('unavailable', 'Agent endpoint did not start. Quit an older running Cadence, then launch the newly built executable.');
}
async function run(args) {
  const { method, params } = parseArgs(args);
  if (method === 'help' || method === '--help') return { ok: true, result: createAgent({}).execute('help', params) };
  if (method === 'start') { await launch(); await waitForEndpoint(); return { ok: true, result: { started: true } }; }
  if (method !== 'status' && !Object.hasOwn(catalog, method)) throw fail('method_not_found', 'Unknown method. Use help.');
  if (method.startsWith('finance.')) finance.validate(method, params);
  let endpoint;
  try { endpoint = loadEndpoint(); }
  catch (cause) { if (process.env.CADENCE_AGENT_FILE) throw cause; await launch(); endpoint = await waitForEndpoint(); }
  const send = current => method.startsWith('finance.') ? financeRequest(discoveryFile(), method, params, () => request(current, method, params)) : request(current, method, params);
  try { return await send(endpoint); }
  catch (cause) {
    if (cause.code !== 'unavailable') throw cause;
    if (process.env.CADENCE_AGENT_FILE) throw cause;
    await launch();
    return send(await waitForEndpoint());
  }
}
if (require.main === module) run(process.argv.slice(2)).then(response => {
  process.stdout.write(JSON.stringify(response) + '\n');
  if (!response.ok) process.exitCode = 1;
}).catch(cause => {
  process.stdout.write(JSON.stringify({ ok: false, error: { code: cause.code || 'invalid_params', message: cause.code ? cause.message : 'Could not read valid CLI input.', ...(cause.requestId ? { requestId: cause.requestId, expectedDatabaseEpoch: cause.expectedDatabaseEpoch } : {}) } }) + '\n');
  process.exitCode = 1;
});
module.exports = { parseArgs, request, run };

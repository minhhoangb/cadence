const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');
const net = require('node:net');
const { spawn } = require('node:child_process');
const cliPath = path.join(__dirname, 'cadence-agent.cjs');
assert.ok(fs.existsSync(cliPath), 'Agent CLI must exist');
const { parseArgs } = require(cliPath);
assert.deepEqual(parseArgs(['tasks.create', '--title', 'Ý tưởng và Rust', '--completed', 'false']), { method: 'tasks.create', params: { title: 'Ý tưởng và Rust', completed: false } });
assert.throws(() => parseArgs(['tasks.list', '--completed', 'yes']), /boolean/i);
assert.throws(() => parseArgs(['tasks.list', '--limit']), /value/i);
assert.throws(() => parseArgs(['tasks.list', '--query', 'a', '--query', 'b']), /duplicate/i);
async function run(args, env) {
  return new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [cliPath, ...args], { env: { ...process.env, ...env }, windowsHide: true, stdio: ['ignore', 'pipe', 'pipe'] });
    let out = '', err = '';
    child.stdout.on('data', c => out += c); child.stderr.on('data', c => err += c);
    child.on('error', reject);
    child.on('close', code => resolve({ code, out, err, body: JSON.parse(out) }));
  });
}
(async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'cadence-cli-test-'));
  const token = 'test-secret';
  let received;
  const server = net.createServer(socket => {
    let raw = '';
    socket.on('data', chunk => {
      raw += chunk;
      if (!raw.includes('\n')) return;
      received = JSON.parse(raw);
      socket.end(JSON.stringify(received.token === token ? { ok: true, result: { title: received.params.title } } : { ok: false, error: { code: 'unauthorized', message: 'Invalid token' } }) + '\n');
    });
  });
  try {
    await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
    const file = path.join(dir, 'agent.json');
    fs.writeFileSync(file, JSON.stringify({ protocol: 1, port: server.address().port, token }));
    const env = { CADENCE_AGENT_FILE: file };
    let result = await run(['tasks.create', '--title', 'Học Rust & giữ $() nguyên'], env);
    assert.equal(result.code, 0, result.out + result.err);
    assert.equal(result.body.result.title, 'Học Rust & giữ $() nguyên');
    assert.equal(received.method, 'tasks.create');
    const input = path.join(dir, 'note.json');
    fs.writeFileSync(input, '\uFEFF' + JSON.stringify({ title: 'Ý tưởng', content: 'Một\nHai' }));
    result = await run(['notes.create', '--input', input], env);
    assert.equal(result.code, 0);
    assert.equal(received.params.content, 'Một\nHai');
    result = await run(['help', '--method', 'tasks.update'], env);
    assert.equal(result.code, 0);
    assert.ok(result.body.result.params.includes('ifRevision'));
    fs.writeFileSync(file, JSON.stringify({ protocol: 1, port: server.address().port, token: 'wrong' }));
    result = await run(['tasks.list'], env);
    assert.equal(result.code, 1);
    assert.equal(result.body.error.code, 'unauthorized');
    assert.ok(!result.out.includes(token), 'Discovery token must not appear in output');
    console.log('agent-cli: passed');
  } finally {
    server.close();
    fs.rmSync(dir, { recursive: true, force: true });
  }
})().catch(error => { console.error(error); process.exitCode = 1; });

import { execFileSync, spawn } from 'node:child_process';
import { createInterface } from 'node:readline';
import { join, resolve } from 'node:path';
import { daemonRequest } from '../integrations/daemon-request.mjs';

export async function startFixture(centerHome: string, user: string) {
  const root = resolve(import.meta.dirname, '..');
  execFileSync('sh', ['scripts/cargo.sh', 'build', '--release', '-p', 'sessora-daemon', '--example', 'ui_fixture'], { cwd: root, stdio: 'inherit' });
  const target = resolve(root, process.env.CARGO_TARGET_DIR || 'native/target');
  const fixture = spawn(join(target, 'release/examples/ui_fixture'), [centerHome, user], { stdio: ['pipe', 'pipe', 'inherit'] });
  const lines = createInterface({ input: fixture.stdout })[Symbol.asyncIterator]();
  const exited = new Promise<number | null>((resolve, reject) => { fixture.once('error', reject); fixture.once('close', resolve); });
  void exited.catch(() => {});
  fixture.stdin.on('error', () => {});
  if ((await lines.next()).value !== 'ready') {
    fixture.kill();
    throw new Error('Rust UI fixture did not start');
  }
  let queue = Promise.resolve();
  const store = {
    call(method: string, params: object) {
      const request = queue.then(async () => {
        fixture.stdin.write(JSON.stringify({ method, params }) + '\n');
        const line = await lines.next();
        if (line.done) throw new Error('Rust fixture stopped before seeding completed');
        const reply = JSON.parse(line.value);
        if (reply.error) throw new Error(`${reply.error}: ${reply.message}`);
        return reply.result;
      });
      queue = request.then(() => {}, () => {});
      return request;
    },
  };
  return {
    store,
    client: { call: (method: string, params: object = {}) => daemonRequest(centerHome, method, params) },
    async close() {
      fixture.stdin.end();
      const timer = setTimeout(() => fixture.kill(), 5000);
      try { if (await exited !== 0) throw new Error('Rust UI fixture did not stop cleanly'); }
      finally { clearTimeout(timer); }
    },
  };
}

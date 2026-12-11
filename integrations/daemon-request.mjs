import { createHmac } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import { createConnection } from 'node:net';
import { join } from 'node:path';

// DSH runs JavaScript plugins. This is only the local Rust daemon transport.
export function daemonRequest(centerHome, method, params = {}) {
  return new Promise((resolve, reject) => {
    const socket = createConnection(join(centerHome, 'daemon.sock'));
    let incoming = '';
    function finish(error, result) {
      socket.destroy();
      if (error) reject(error); else resolve(result);
    }
    socket.setEncoding('utf8');
    socket.setTimeout(12_000, () => finish(new Error('Sessora 请求超时。')));
    socket.on('error', finish);
    socket.once('end', () => finish(new Error('Sessora 本机连接已关闭。')));
    socket.once('connect', async () => {
      try {
        const key = await readFile(join(centerHome, 'auth.key'));
        const payload = Buffer.from(JSON.stringify({ scope: { admin: true }, exp: Date.now() + 60_000 })).toString('base64url');
        const signature = createHmac('sha256', key).update(payload).digest('base64url');
        socket.write(JSON.stringify({ jsonrpc: '2.0', id: 1, method, params, auth: `${payload}.${signature}` }) + '\n');
      } catch (error) { finish(error); }
    });
    socket.on('data', data => {
      incoming += data;
      if (incoming.length > 2 * 1024 * 1024) return finish(new Error('Sessora 响应超过大小限制。'));
      const newline = incoming.indexOf('\n');
      if (newline === -1) return;
      try {
        const reply = JSON.parse(incoming.slice(0, newline));
        if (reply.error) {
          return finish(Object.assign(new Error(reply.error.message), { code: reply.error.data?.code }));
        }
        finish(null, reply.result);
      } catch (error) { finish(error); }
    });
  });
}

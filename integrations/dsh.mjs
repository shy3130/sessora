import { execFile } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { existsSync } from 'node:fs';
import { homedir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';
import { daemonRequest } from './daemon-request.mjs';

export const name = 'sessora-live';
export const inject = ['tools', 'workingDirectory'];
const launch = promisify(execFile);
const disabled = () => /^(1|true)$/i.test(process.env.SESSORA_OFF || '');
const output = {
  schema: { type: 'object', properties: { json: { type: 'string' } }, required: ['json'], additionalProperties: false },
  render: (_args, value) => [{ type: 'text', text: value.json }],
};

function defaultBinary() {
  for (const rel of ['../dist/sessora', '../../MacOS/sessora']) {
    const cand = fileURLToPath(new URL(rel, import.meta.url));
    if (existsSync(cand)) return cand;
  }
  return fileURLToPath(new URL('../dist/sessora', import.meta.url));
}

export function apply(ctx, config = {}) {
  const centerHome = resolve(config.home || process.env.SESSORA_HOME || join(homedir(), '.sessora'));
  const binary = config.command || defaultBinary();
  const runs = new Map(), pending = new Map(), settled = new Set();
  let starting;
  const warn = error => {
    if (!['PROJECT_UNKNOWN', 'PROJECT_MISMATCH'].includes(error?.code)) ctx.logger?.warn('Sessora: ' + String(error?.message || error));
  };
  async function send(params) {
    try { return await daemonRequest(centerHome, 'hook.dsh', params); }
    catch (error) {
      if (!['ENOENT', 'ECONNREFUSED'].includes(error.code) || ['after_tool', 'end', 'heartbeat'].includes(params.event)) throw error;
      starting ||= launch(binary, ['daemon', 'start', '--home', centerHome], { timeout: 5000 }).finally(() => { starting = null; });
      await starting;
      return daemonRequest(centerHome, 'hook.dsh', params);
    }
  }
  async function call(agent, signal, event, params = {}) {
    const cwd = event === 'after_tool' || event === 'end'
      ? runs.get(agent.id)?.cwd || agent.session?.header?.cwd
      : await ctx.workingDirectory.ensure(agent, signal);
    if (!cwd) return {};
    const result = await send({ event, session_id: agent.id, cwd, project_id: config.project_id, ...params });
    if (result.run_id) runs.set(agent.id, { cwd, id: result.run_id });
    return result;
  }
  const lookup = event => async (args, exec) => {
    if (!exec.agent || disabled()) throw new Error('Sessora 历史读取需要已开启的 DSH 会话。');
    const result = await call(exec.agent, exec.signal, event, { args });
    return { json: JSON.stringify(result.history) };
  };
  ctx.tools.register({ name: 'sessora_search', description: '搜索当前项目跨工具的共享历史，返回带来源的 uid 和 event_id。',
    parameters: { type: 'object', properties: { q: { type: 'string', minLength: 3, maxLength: 256 }, harness: { type: 'string', enum: ['codex', 'dsh', 'zcode', 'claude', 'antigravity'] }, limit: { type: 'integer', minimum: 1, maximum: 100 } }, required: ['q'], additionalProperties: false },
    output, isConcurrencySafe: () => true, execute: lookup('search') });
  ctx.tools.register({ name: 'sessora_read', description: '读取 sessora_search 命中的原文。长记录可按 next_offset 继续读取。',
    parameters: { type: 'object', properties: { uid: { type: 'string' }, event_id: { type: 'string' }, offset: { type: 'integer', minimum: 0 }, max_chars: { type: 'integer', minimum: 512, maximum: 100000 } }, required: ['uid'], additionalProperties: false },
    output, isConcurrencySafe: () => true, execute: lookup('read') });

  ctx.on('agent/pre-step', async ({ agent, signal }, next) => {
    const decision = await next();
    if (decision.kind === 'reject' || signal.aborted || disabled()) return decision;
    try {
      const user = decision.messages.findLast(message => message.role === 'user' && (!message.source?.kind || message.source.kind === 'user'));
      const objective = user?.content.filter(part => part.type === 'text').map(part => part.text).join('\n').slice(0, 2000);
      const { context: text } = await call(agent, signal, 'context', { objective });
      if (!text || signal.aborted) return decision;
      const content = Object.freeze([Object.freeze({ type: 'text', text })]);
      const source = Object.freeze({ kind: 'sessora-context', form: 'snapshot', sections: Object.freeze([Object.freeze({ name: 'sessora', text })]) });
      return { ...decision, messages: [...decision.messages, Object.freeze({ id: randomUUID(), role: 'user', content, source })] };
    } catch (error) { warn(error); return decision; }
  }, { prepend: true });
  ctx.on('tools/pre-execute', async (exec, next) => {
    const decision = await next();
    if (decision.kind !== 'allow' || !exec.agent || disabled()) return decision;
    try {
      const result = await call(exec.agent, exec.signal, 'before_tool', { tool_name: exec.name, tool_input: exec.arguments || {}, tool_call_id: exec.callId });
      if (result.advisory?.length) ctx.logger?.warn('Sessora 冲突提醒：' + JSON.stringify(result.advisory));
    } catch (error) { warn(error); }
    return decision;
  }, { prepend: true });
  const finish = ({ agent, signal, callId }) => call(agent, signal, 'after_tool', { tool_call_id: callId }).catch(warn);
  ctx.get('jobs')?.events.subscribe({}, event => {
    if (event.type !== 'settled') return;
    const id = event.job.id;
    settled.add(id);
    if (settled.size > 256) settled.delete(settled.values().next().value);
    if (pending.has(id)) { void finish(pending.get(id)); pending.delete(id); }
  });
  ctx.on('tools/result', async (exec, result) => {
    if (!exec.agent || disabled()) return;
    const value = result.value;
    if (value?.jobId && ['background', 'promoted'].includes(value.kind) && !settled.has(value.jobId)) {
      pending.set(value.jobId, { agent: exec.agent, signal: exec.signal, callId: exec.callId });
    } else await finish(exec);
  });
  ctx.on('agent/disposed', async ({ agent }) => {
    if (!disabled() && runs.has(agent.id)) await call(agent, undefined, 'end').catch(warn);
    runs.delete(agent.id);
  });
  const timer = setInterval(() => {
    if (disabled() || !runs.size) return;
    const ids = [...runs.values()].map(run => run.id);
    for (let i = 0; i < ids.length; i += 100) void send({ event: 'heartbeat', run_ids: ids.slice(i, i + 100) }).catch(() => {});
  }, 10_000);
  timer.unref();
  ctx.effect(() => () => { clearInterval(timer); runs.clear(); pending.clear(); });
}

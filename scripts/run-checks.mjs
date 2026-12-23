// Project check for `ds check` (.dev-standards.json). Usage: node scripts/run-checks.mjs docs|core|full
// Independent steps run at the same time. cargo comes after the frontend build, because
// tauri::generate_context! embeds dist/, and its steps run in turn (they share the target lock).
// full also queries the Rust and npm advisory databases: it needs network access (and cargo-deny),
// and fails without it.
import { spawn } from 'node:child_process';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const scope = process.argv[2];
if (!['docs', 'core', 'full'].includes(scope)) {
  console.error('usage: node scripts/run-checks.mjs docs|core|full');
  process.exit(2);
}

// Prints the output in one piece when the step ends; resolves to whether it passed.
function step(name, command, cwd = root) {
  const start = Date.now();
  return new Promise((done) => {
    const child = spawn(command, { cwd, shell: true, windowsHide: true, stdio: ['ignore', 'pipe', 'pipe'] });
    const out = [];
    child.stdout.on('data', (d) => out.push(d));
    child.stderr.on('data', (d) => out.push(d));
    const end = (ok) => {
      if (!ok) process.stdout.write(Buffer.concat(out));
      console.log(`[${ok ? ' OK ' : 'FAIL'}] ${name} (${Math.round((Date.now() - start) / 1000)}s)`);
      done(ok);
    };
    child.on('error', () => end(false));
    child.on('close', (code) => end(code === 0));
  });
}

const first = [step('gitleaks', 'gitleaks git --no-banner --redact .')];
if (scope !== 'docs') {
  first.push(
    step('translations', 'bun run check:i18n'),
    step('frontend tests', 'bun test ./tests/'),
    step('TypeScript', 'bun x tsc --noEmit'),
    step('frontend build', 'bun x vite build'),
  );
}
if (scope === 'full') {
  first.push(
    step('Rust advisories', 'cargo deny --locked check advisories', resolve(root, 'src-tauri')),
    step('npm advisories', 'bun audit --audit-level=high'),
  );
}
let ok = (await Promise.all(first)).every(Boolean);
if (ok && scope !== 'docs') {
  const tauri = resolve(root, 'src-tauri');
  ok = await step('cargo clippy', 'cargo clippy --locked --all-targets', tauri);
  ok = await step('cargo test', 'cargo test --locked', tauri) && ok;
}
process.exit(ok ? 0 : 1);

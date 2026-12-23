// The security settings of the app (T-011).
import { describe, expect, test } from 'bun:test';
import pkg from '../package.json';
import capability from '../src-tauri/capabilities/default.json';
import tauri from '../src-tauri/tauri.conf.json';
import vite from '../vite.config';

const security = tauri.app.security as { csp: Record<string, string> | null; dangerousDisableAssetCspModification?: unknown };

describe('content security policy', () => {
  test('allows only the resources of the app and the backend', () => {
    // No inline script, no eval and no other address. Styles are set at run time (Radix, sonner).
    expect(security.csp).toEqual({
      'default-src': "'self'",
      'script-src': "'self'",
      'style-src': "'self' 'unsafe-inline'",
      'img-src': "'self'",
      'font-src': "'self'",
      'connect-src': 'ipc: http://ipc.localhost',
      'object-src': "'none'",
      'base-uri': "'none'",
      'form-action': "'none'",
      'frame-src': "'none'",
    });
  });

  test('tauri still protects the scripts', () => {
    // true would also turn off the hashes and nonces of the scripts.
    expect(['', 'style-src']).toContain(String(security.dangerousDisableAssetCspModification ?? ''));
  });
});

test('the window has only the permissions the frontend uses', () => {
  expect([...capability.permissions].sort()).toEqual([
    'core:app:allow-version',
    'core:event:allow-listen',
    'core:event:allow-unlisten',
    'core:window:allow-hide',
    'core:window:allow-minimize',
    'core:window:allow-start-dragging',
    'notification:allow-is-permission-granted',
    'notification:allow-notify',
    'notification:allow-request-permission',
  ]);
});

test('there are no unused plugins', () => {
  expect(Object.keys(pkg.dependencies).filter((p) => p.startsWith('@tauri-apps/')).sort()).toEqual(['@tauri-apps/api', '@tauri-apps/plugin-notification']);
});

test('the development server is not open to the network', () => {
  const host = (vite as { server?: { host?: unknown } }).server?.host;
  expect([undefined, false, 'localhost', '127.0.0.1']).toContain(host as never);
});

import { expect, test } from 'bun:test';

// The store reads localStorage when it is created: provide an empty one before loading it.
const items = new Map<string, string>();
globalThis.localStorage = {
  getItem: (key: string) => items.get(key) ?? null,
  setItem: (key: string, value: string) => void items.set(key, value),
  removeItem: (key: string) => void items.delete(key),
} as unknown as Storage;
const { useUpsStore } = await import('../src/store/upsStore');

async function load(state: unknown) {
  items.set('ups-storage', JSON.stringify({ state, version: 0 }));
  await useUpsStore.persist.rehydrate();
  return useUpsStore.getState();
}

test('invalid saved numbers are replaced when the settings are loaded', async () => {
  const state = await load({
    ratedPower: -4,
    fullLoadRuntime: 30,
    theme: 'dark',
    config: { host: 'nas', port: 70000, ups_name: 'ups' },
    shutdownConfig: { enabled: true, batteryThreshold: -5, runtimeThreshold: 77, stopType: 'Hibernate', delaySeconds: 1e20 },
  });
  expect(state.ratedPower).toBe(0);
  expect(state.fullLoadRuntime).toBe(30);
  expect(state.theme).toBe('dark');
  expect(state.config).toEqual({ host: 'nas', port: 3493, ups_name: 'ups' } as never);
  // The connection-lost fields were not saved: the defaults fill them.
  expect(state.shutdownConfig).toEqual({
    enabled: true,
    batteryThreshold: 30,
    runtimeThreshold: 77,
    stopType: 'Hibernate',
    delaySeconds: 15,
    connectionLostEnabled: false,
    connectionLostSeconds: 60,
  });
});

test('the login status changes only when it differs', () => {
  let changes = 0;
  const stop = useUpsStore.subscribe(() => changes++);
  const { setLoginState } = useUpsStore.getState();
  const steps = [
    { kind: 'waiting' },
    { kind: 'loggedIn' },
    { kind: 'rejected', detail: 'ACCESS-DENIED' },
    { kind: 'rejected', detail: 'UNKNOWN' },
    { kind: 'off' },
  ] as const;
  steps.forEach((step, i) => {
    setLoginState({ ...step });
    setLoginState({ ...step });
    expect(useUpsStore.getState().loginState).toEqual(step);
    expect(changes).toBe(i + 1);
  });
  stop();
  expect(items.get('ups-storage')).not.toContain('loginState');
});

import { describe, expect, test } from 'bun:test';
import { NUMBER_SETTINGS, parseNumberSetting, repairSettings, type NumberSetting } from '../src/lib/numberSetting';

const names = Object.keys(NUMBER_SETTINGS) as NumberSetting[];

test('the ranges and defaults are the approved ones', () => {
  expect(
    Object.fromEntries(names.map((n) => [n, [NUMBER_SETTINGS[n].min, NUMBER_SETTINGS[n].max, NUMBER_SETTINGS[n].fallback]])),
  ).toEqual({
    port: [1, 65535, 3493],
    batteryThreshold: [1, 100, 30],
    runtimeThreshold: [1, 86400, 120],
    delaySeconds: [1, 3600, 15],
    connectionLostSeconds: [1, 3600, 60],
    ratedPower: [0, 1000000, 0],
    fullLoadRuntime: [0, 1440, 0],
  });
});

describe.each(names)('%s', (name) => {
  const { min, max } = NUMBER_SETTINGS[name];

  test('accepts the whole range and nothing outside it', () => {
    expect(parseNumberSetting(name, String(min))).toBe(min);
    expect(parseNumberSetting(name, String(max))).toBe(max);
    expect(parseNumberSetting(name, ` ${max} `)).toBe(max);
    expect(parseNumberSetting(name, String(min - 1))).toBeNull();
    expect(parseNumberSetting(name, String(max + 1))).toBeNull();
  });

  test('accepts only whole decimal numbers', () => {
    const invalid = ['3o', 'abc', '1.5', '1,5', '-1', '+5', '1e2', '0x10', '5 5', 'NaN', 'Infinity', '５', '9'.repeat(400), '9'.repeat(1_000_000) + 'x'];
    for (const text of invalid) {
      expect(parseNumberSetting(name, text)).toBeNull();
    }
  });

  test('may be empty only if it is optional', () => {
    const empty = name === 'ratedPower' || name === 'fullLoadRuntime' ? 0 : null;
    expect(parseNumberSetting(name, '')).toBe(empty);
    expect(parseNumberSetting(name, '  ')).toBe(empty);
  });
});

describe('saved settings', () => {
  const good = {
    config: { host: 'nas', port: 3493, username: 'u', ups_name: 'ups' },
    shutdownConfig: { enabled: true, batteryThreshold: 42, runtimeThreshold: 77, stopType: 'Hibernate', delaySeconds: 33, connectionLostEnabled: true, connectionLostSeconds: 90 },
    ratedPower: 1500,
    fullLoadRuntime: 12,
    theme: 'dark',
  };

  test('valid ones stay as they are', () => {
    expect(repairSettings(good)).toEqual(good);
  });

  test('invalid numbers become the default, everything else stays', () => {
    for (const bad of [-1, 0, 1.5, 1e20, null, '30', NaN]) {
      const saved = {
        ...good,
        config: { ...good.config, port: bad },
        shutdownConfig: { ...good.shutdownConfig, batteryThreshold: bad, runtimeThreshold: bad, delaySeconds: bad, connectionLostSeconds: bad },
      };
      expect(repairSettings(saved)).toEqual({
        ...good,
        config: { ...good.config, port: 3493 },
        shutdownConfig: { ...good.shutdownConfig, batteryThreshold: 30, runtimeThreshold: 120, delaySeconds: 15, connectionLostSeconds: 60 },
      } as never);
    }
    const saved = { ...good, ratedPower: -5, fullLoadRuntime: 1e9 };
    expect(repairSettings(saved)).toEqual({ ...good, ratedPower: 0, fullLoadRuntime: 0 });
  });

  test('the input is not changed', () => {
    const saved = { config: { port: -1 }, shutdownConfig: { delaySeconds: -1 } };
    repairSettings(saved);
    expect(saved).toEqual({ config: { port: -1 }, shutdownConfig: { delaySeconds: -1 } });
  });

  test('missing parts stay missing', () => {
    expect(repairSettings({})).toEqual({});
    expect(repairSettings({ config: null, ratedPower: null })).toEqual({ config: null, ratedPower: null });
    expect(repairSettings({ shutdownConfig: { enabled: true } })).toEqual({ shutdownConfig: { enabled: true } });
    expect(repairSettings(undefined)).toBeUndefined();
    expect(repairSettings(null)).toBeNull();
  });
});

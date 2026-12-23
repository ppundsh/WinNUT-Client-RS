// Ranges, parsing and repair of the number settings, shared by the settings dialog and the store.

export type NumberSetting =
  | 'port'
  | 'batteryThreshold'
  | 'runtimeThreshold'
  | 'delaySeconds'
  | 'connectionLostSeconds'
  | 'ratedPower'
  | 'fullLoadRuntime';

interface NumberRange {
  min: number;
  max: number;
  fallback: number;
  /** May be left empty, which means "not set" (the fallback). */
  optional: boolean;
}

export const NUMBER_SETTINGS: Readonly<Record<NumberSetting, NumberRange>> = {
  port: { min: 1, max: 65535, fallback: 3493, optional: false },
  batteryThreshold: { min: 1, max: 100, fallback: 30, optional: false },
  runtimeThreshold: { min: 1, max: 86400, fallback: 120, optional: false },
  delaySeconds: { min: 1, max: 3600, fallback: 15, optional: false },
  connectionLostSeconds: { min: 1, max: 3600, fallback: 60, optional: false },
  ratedPower: { min: 0, max: 1000000, fallback: 0, optional: true },
  fullLoadRuntime: { min: 0, max: 1440, fallback: 0, optional: true },
};

function inRange(name: NumberSetting, value: unknown): boolean {
  const { min, max } = NUMBER_SETTINGS[name];
  return typeof value === 'number' && Number.isInteger(value) && value >= min && value <= max;
}

/** The number typed in a field, or null if it is not a whole number in the range. */
export function parseNumberSetting(name: NumberSetting, text: string): number | null {
  const trimmed = text.trim();
  const { fallback, optional } = NUMBER_SETTINGS[name];
  if (trimmed === '') return optional ? fallback : null;
  if (!/^[0-9]+$/.test(trimmed)) return null;
  const value = Number(trimmed);
  return inRange(name, value) ? value : null;
}

// A copy of `group` with the invalid numbers among `names` replaced; absent fields stay absent.
function repairGroup(group: unknown, names: NumberSetting[]): unknown {
  if (typeof group !== 'object' || group === null) return group;
  const fixed: Record<string, unknown> = { ...group };
  for (const name of names) {
    if (name in fixed && !inRange(name, fixed[name])) fixed[name] = NUMBER_SETTINGS[name].fallback;
  }
  return fixed;
}

/** Saved settings with every invalid number replaced by its default. The input is not changed. */
export function repairSettings<T>(saved: T): T {
  if (typeof saved !== 'object' || saved === null) return saved;
  const fixed: Record<string, unknown> = { ...(saved as Record<string, unknown>) };
  if ('config' in fixed) fixed.config = repairGroup(fixed.config, ['port']);
  if ('shutdownConfig' in fixed) {
    fixed.shutdownConfig = repairGroup(fixed.shutdownConfig, [
      'batteryThreshold',
      'runtimeThreshold',
      'delaySeconds',
      'connectionLostSeconds',
    ]);
  }
  // null is a valid "not set" for these two.
  for (const name of ['ratedPower', 'fullLoadRuntime'] as const) {
    if (fixed[name] != null && !inRange(name, fixed[name])) fixed[name] = NUMBER_SETTINGS[name].fallback;
  }
  return fixed as T;
}

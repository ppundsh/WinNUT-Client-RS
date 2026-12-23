import type { LangSetting } from '../i18n/languages';

export interface UpsData {
  status: string;
  battery_charge?: number;
  battery_runtime?: number;
  battery_voltage?: number;
  battery_type?: string;
  input_voltage?: number;
  input_frequency?: number;
  input_voltage_fault?: number;
  output_voltage?: number;
  output_frequency?: number;
  output_voltage_nominal?: number;
  output_frequency_nominal?: number;
  ups_load?: number;
  ups_realpower_nominal?: number;
  ups_power_nominal?: number; // VA
  power_watts?: number;
  ups_mfr?: string;
  ups_model?: string;
  ups_serial?: string;
  ups_firmware?: string;
  ups_type?: string;
  ups_beeper_status?: string;
  driver_version?: string;
  driver_name?: string;

  // Standardization Extensions
  ambient_temp?: number;
  output_current?: number;
  battery_current?: number;
  ups_realpower?: number;
  extended_vars?: Record<string, string>;
}

/** Result of the `autostart_status` / `set_autostart` commands. */
export interface AutostartStatus {
  supported: boolean;
  enabled: boolean;
  stalePath: boolean;
  disabledByUser: boolean;
  command: string | null;
}

/** Result of the `get_power_capabilities` command. */
export interface PowerCapabilities {
  sleep: boolean;
  hibernate: boolean;
  modernStandby: boolean;
}

/** Result of the `test_nut_connection` command ("Test & Connect"). */
export interface ConnectionTest {
  model: string | null;
  status: string;
  commands: number;
  auth: { kind: 'none' } | { kind: 'ok' } | { kind: 'rejected'; detail: string };
}

/** Payload of the `ups-login` event: whether this computer is logged in to the UPS on the NUT server. */
export type LoginState =
  | { kind: 'off' | 'noCredentials' | 'waiting' | 'loggedIn' | 'noAnswer' }
  | { kind: 'rejected'; detail: string };

export interface NutConfig {
  host: string;
  port: number;
  username?: string;
  password?: string;
  ups_name: string;
}

export type ShutdownType = 'Shutdown' | 'Hibernate' | 'Sleep';

export interface ShutdownConfig {
  enabled: boolean;
  batteryThreshold: number; // %
  runtimeThreshold: number; // seconds
  stopType: ShutdownType;
  delaySeconds: number;
  connectionLostEnabled: boolean;
  connectionLostSeconds: number;
}

export interface EventLog {
  id: string;
  time: string;
  message: string;
  type: 'info' | 'warning' | 'error';
}

export interface HistoryStats {
  min_input_voltage: number;
  max_input_voltage: number;
  avg_input_voltage: number;
  min_output_voltage: number;
  max_output_voltage: number;
  avg_output_voltage: number;
  max_load: number;
  avg_load: number;
  min_battery: number;
  avg_battery: number;
  data_points: number;
  outages: number;
}

export interface UpsState {
  data: UpsData | null;
  history: { time: string; load: number; watts: number }[];
  events: EventLog[];
  error: string | null;
  isConnected: boolean;
  lastUpdated: number | null;
  ratedPower: number | null; // Manually configured rated power
  fullLoadRuntime: number | null; // Minutes at 100% load
  config: NutConfig | null; // Persisted connection settings
  shutdownConfig: ShutdownConfig; // Persistence for shutdown logic
  supportedCommands: string[]; // List of commands the UPS supports
  loginState: LoginState | null; // Not persisted; null until the first `ups-login` event
  theme: 'system' | 'light' | 'dark' | 'catppuccin' | 'dracula' | 'nord' | 'monokai' | 'github-dark';
  language: LangSetting;
  /** Show metric cards the UPS does not report (as "--") instead of replacing them. */
  showEmptyMetrics: boolean;
  setShowEmptyMetrics: (show: boolean) => void;
  setLanguage: (language: LangSetting) => void;
  setUpsData: (data: UpsData) => void;
  setError: (error: string | null) => void;
  setConnected: (isConnected: boolean) => void;
  setRatedPower: (watts: number | null) => void;
  setFullLoadRuntime: (minutes: number | null) => void;
  setConfig: (config: NutConfig | null) => void;
  setShutdownConfig: (config: ShutdownConfig) => void;
  setSupportedCommands: (commands: string[]) => void;
  setLoginState: (loginState: LoginState) => void;
  setTheme: (theme: 'system' | 'light' | 'dark' | 'catppuccin' | 'dracula' | 'nord' | 'monokai' | 'github-dark') => void;
  clearEvents: () => void;
}

import { useState, useEffect, useRef } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Dialog, DialogContent, DialogHeader, DialogTitle, DialogTrigger, DialogFooter, DialogDescription } from '@/components/ui/dialog';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { useUpsStore } from '@/store/upsStore';
import { Settings, Server, Shield, LayoutGrid, HardDrive } from 'lucide-react';
import { ShutdownType } from "../../types/ups";
import { toast } from 'sonner';
import { useUpdater } from '../../hooks/useUpdater';
import { useShutdownMonitor } from '../../hooks/useShutdownMonitor';
import { Download, RefreshCw, RotateCw } from 'lucide-react';
import { MdPalette } from "react-icons/md";
import { FaMoon, FaSun, FaDesktop, FaCat, FaSnowflake, FaGhost, FaCode, FaGithub } from "react-icons/fa";
import { getVersion } from '@tauri-apps/api/app';
import { useT, describeError, LANGUAGES, type LangSetting } from '@/i18n';
import { NUMBER_SETTINGS, parseNumberSetting, type NumberSetting } from '@/lib/numberSetting';
import { Languages } from 'lucide-react';
import type { AutostartStatus, ConnectionTest, PowerCapabilities } from '../../types/ups';

// The number fields in screen order: the first invalid one gets the focus.
const NUMBER_FIELDS: Record<NumberSetting, { id: string; tab: 'connection' | 'shutdown' }> = {
  port: { id: 'port', tab: 'connection' },
  ratedPower: { id: 'rated', tab: 'connection' },
  fullLoadRuntime: { id: 'runtime', tab: 'connection' },
  batteryThreshold: { id: 'batteryThreshold', tab: 'shutdown' },
  runtimeThreshold: { id: 'runtimeThreshold', tab: 'shutdown' },
  delaySeconds: { id: 'delaySeconds', tab: 'shutdown' },
  connectionLostSeconds: { id: 'connectionLostSeconds', tab: 'shutdown' },
};
const ALL_NUMBERS = Object.keys(NUMBER_FIELDS) as NumberSetting[];

export function SettingsModal() {
  const { config, setConfig, ratedPower, setRatedPower, fullLoadRuntime, setFullLoadRuntime, shutdownConfig, setShutdownConfig, theme, setTheme, language, setLanguage, showEmptyMetrics, setShowEmptyMetrics } = useUpsStore();
  const tr = useT();
  const [open, setOpen] = useState(false);
  // Inline result of the last "Test & Connect" (cleared when the credentials change).
  const [testResult, setTestResult] = useState<{ tone: 'ok' | 'info' | 'warn'; text: string } | null>(null);
  const [activeTab, setActiveTab] = useState<'general' | 'connection' | 'shutdown' | 'update' | 'appearance' | 'data'>('general');
  const [appVersion, setAppVersion] = useState("...");

  // Updater
  const { status: updateStatus, error: updateError, progress: updateProgress, newVersion, notes: updateNotes, checkUpdate, downloadUpdate, installUpdate, discardUpdate } = useUpdater();
  const cancelInstallRef = useRef<HTMLButtonElement>(null);
  // Where the focus returns when the confirmation closes: it has no trigger of its own.
  const installButtonRef = useRef<HTMLButtonElement>(null);
  const settingsContentRef = useRef<HTMLDivElement>(null);
  const settingsTriggerRef = useRef<HTMLButtonElement>(null);
  const { countdown } = useShutdownMonitor();

  // Start with Windows: state read back from the registry by the backend (autostart.rs).
  const [autostart, setAutostart] = useState<AutostartStatus | null>(null);
  const [autostartError, setAutostartError] = useState<string | null>(null);
  const [autostartBusy, setAutostartBusy] = useState(false);
  const autostartOn = autostart?.enabled ?? false;

  // keepError: after a failed change, refresh the switch but keep the error visible.
  const refreshAutostart = (keepError = false) =>
    invoke<AutostartStatus>('autostart_status')
      .then((st) => { setAutostart(st); if (!keepError) setAutostartError(null); })
      .catch((e) => setAutostartError(String(e)));

  useEffect(() => {
    getVersion().then(setAppVersion);
  }, []);

  // Sleep / hibernate availability of this PC (re-checked whenever the dialog opens,
  // e.g. after `powercfg /hibernate on`). null = unknown (not on Windows / not loaded yet).
  const [powerCaps, setPowerCaps] = useState<PowerCapabilities | null>(null);

  // Sync autostart status and power capabilities when modal opens
  useEffect(() => {
    if (open) {
      refreshAutostart();
      invoke<PowerCapabilities>('get_power_capabilities').then(setPowerCaps).catch(() => setPowerCaps(null));
    }
  }, [open]);

  const actionAvailable = (action: ShutdownType) =>
    action === 'Shutdown' || powerCaps === null ? true : action === 'Hibernate' ? powerCaps.hibernate : powerCaps.sleep;

  const toggleAutostart = async (checked: boolean) => {
    if (autostartBusy) return;
    setAutostartBusy(true);
    try {
      // The backend writes the registry, reads it back and fails if the change did not stick.
      const st = await invoke<AutostartStatus>('set_autostart', { enabled: checked });
      setAutostart(st);
      setAutostartError(null);
      if (checked) toast.success(tr("settings.autostart.enabled"));
      else toast.info(tr("settings.autostart.disabled"));
    } catch (e) {
      console.error("Autostart toggle failed:", e);
      const msg = e instanceof Error ? e.message : String(e);
      setAutostartError(msg);
      toast.error(tr('settings.autostart.error', { error: msg }));
      refreshAutostart(true);
    } finally {
      setAutostartBusy(false);
    }
  };

  // Connection State
  const [host, setHost] = useState(config?.host || "");
  const [port, setPort] = useState(config?.port?.toString() || "3493");
  const [username, setUsername] = useState(config?.username || "");
  const [password, setPassword] = useState(config?.password || "");
  const [upsName, setUpsName] = useState(config?.ups_name || "ups");
  const [ratedPowerInput, setRatedPowerInput] = useState(ratedPower?.toString() || "");
  const [fullLoadRuntimeInput, setFullLoadRuntimeInput] = useState(fullLoadRuntime?.toString() || "");

  // Discovery State
  const [isScanning, setIsScanning] = useState(false);
  const [discoveredIps, setDiscoveredIps] = useState<string[]>([]);
  const [upsNames, setUpsNames] = useState<string[]>([]);
  const [isFetchingUps, setIsFetchingUps] = useState(false);

  // Shutdown State
  const [shutdownEnabled, setShutdownEnabled] = useState(shutdownConfig.enabled);
  const [batteryThreshold, setBatteryThreshold] = useState(shutdownConfig.batteryThreshold.toString());
  const [runtimeThreshold, setRuntimeThreshold] = useState(shutdownConfig.runtimeThreshold.toString());
  const [stopType, setStopType] = useState<ShutdownType>(shutdownConfig.stopType);
  // What "Test" (and a real trigger) will actually do: unavailable suspend states fall back to Shutdown.
  const testAction: ShutdownType = actionAvailable(stopType) ? stopType : 'Shutdown';
  const [delaySeconds, setDelaySeconds] = useState(shutdownConfig.delaySeconds.toString());
  const [connectionLostEnabled, setConnectionLostEnabled] = useState(shutdownConfig.connectionLostEnabled);
  const [connectionLostSeconds, setConnectionLostSeconds] = useState(shutdownConfig.connectionLostSeconds.toString());

  // Test Countdown State
  const [testCountdown, setTestCountdown] = useState<number | null>(null);

  useEffect(() => {
    if (config) {
      setHost(config.host);
      setPort(config.port.toString());
      setUsername(config.username || "");
      setPassword(config.password || "");
      setUpsName(config.ups_name || "ups");
    }
  }, [config]);

  useEffect(() => {
    let timer: number | null = null;

    // For non-Shutdown types (Hibernate/Sleep) or if we want manual countdown
    if (testAction !== 'Shutdown' && testCountdown !== null && testCountdown > 0) {
      timer = window.setInterval(() => {
        setTestCountdown(prev => (prev !== null ? prev - 1 : null));
      }, 1000);
    } else if (testCountdown === 0 && testAction !== 'Shutdown') {
      // Hibernate/Sleep trigger at 0
      invoke('trigger_system_stop', { actionType: testAction, delaySec: 0 })
        .catch(err => toast.error(tr('sd.error', { error: String(err) })));
      setTestCountdown(null);
    }

    return () => {
      if (timer) window.clearInterval(timer);
    };
  }, [testCountdown, testAction]);

  // Handle Shutdown Test Start (Native Timer)
  useEffect(() => {
    if (testCountdown === 15 && testAction === 'Shutdown') {
      // Trigger native Windows shutdown with 15s delay immediately
      invoke('trigger_system_stop', { actionType: 'Shutdown', delaySec: 15 })
        .then(() => toast.success(tr('sd.scheduled')))
        .catch(err => toast.error(tr('sd.error', { error: String(err) })));

      // Optimization: We don't need to block UI, but we can set countdown to null effectively
      // or keep it to show a "Cancel" button?
      // Let's keep a visual countdown for the cancel button utility, but not trigger again at 0.
      const timer = window.setInterval(() => {
        setTestCountdown(prev => {
          if (prev === null || prev <= 0) return null;
          return prev - 1;
        });
      }, 1000);
      return () => clearInterval(timer);
    }
  }, [testCountdown, testAction]);

  // Number fields rejected by the last check, and the one waiting to receive the focus.
  const [invalidNumbers, setInvalidNumbers] = useState<ReadonlySet<NumberSetting>>(new Set());
  const [focusNumber, setFocusNumber] = useState<NumberSetting | null>(null);

  // Runs after the tab of the field has been rendered.
  useEffect(() => {
    if (focusNumber === null) return;
    const { id } = NUMBER_FIELDS[focusNumber];
    document.getElementById(id)?.focus();
    document.getElementById(`${id}-error`)?.scrollIntoView({ block: 'nearest' });
    setFocusNumber(null);
  }, [focusNumber]);

  const numberInputs: Record<NumberSetting, [string, (text: string) => void]> = {
    port: [port, setPort],
    ratedPower: [ratedPowerInput, setRatedPowerInput],
    fullLoadRuntime: [fullLoadRuntimeInput, setFullLoadRuntimeInput],
    batteryThreshold: [batteryThreshold, setBatteryThreshold],
    runtimeThreshold: [runtimeThreshold, setRuntimeThreshold],
    delaySeconds: [delaySeconds, setDelaySeconds],
    connectionLostSeconds: [connectionLostSeconds, setConnectionLostSeconds],
  };
  // The wait time is not used (and cannot be edited) while its condition is off.
  const isUnused = (name: NumberSetting) => name === 'connectionLostSeconds' && !connectionLostEnabled;

  // The values of the named fields, or null after marking the invalid ones and going to the first.
  const readNumbers = (names: NumberSetting[]) => {
    const values = {} as Record<NumberSetting, number>;
    const bad: NumberSetting[] = [];
    for (const name of names) {
      const value = parseNumberSetting(name, numberInputs[name][0]);
      if (value !== null) values[name] = value;
      else if (isUnused(name)) values[name] = shutdownConfig.connectionLostSeconds;
      else bad.push(name);
    }
    setInvalidNumbers((prev) => new Set([...[...prev].filter((n) => !names.includes(n)), ...bad]));
    if (bad.length === 0) return values;
    setActiveTab(NUMBER_FIELDS[bad[0]].tab);
    setFocusNumber(bad[0]);
    return null;
  };

  const showsError = (name: NumberSetting) => invalidNumbers.has(name) && !isUnused(name);

  const numberProps = (name: NumberSetting) => {
    const { id } = NUMBER_FIELDS[name];
    const [value, setValue] = numberInputs[name];
    return {
      id,
      value,
      onChange: (e: React.ChangeEvent<HTMLInputElement>) => {
        const text = e.target.value;
        setValue(text);
        if (parseNumberSetting(name, text) !== null) {
          setInvalidNumbers((prev) => new Set([...prev].filter((n) => n !== name)));
        }
      },
      'aria-invalid': showsError(name),
      'aria-describedby': showsError(name) ? `${id}-error` : undefined,
    };
  };

  // A row of its own under the input, inside the 4-column grid of the field.
  const numberError = (name: NumberSetting) =>
    showsError(name) && (
      <p id={`${NUMBER_FIELDS[name].id}-error`} className="col-start-2 col-span-3 -mt-3 text-[10px] leading-snug text-red-600 dark:text-red-400">
        {tr('settings.numberRange', { min: NUMBER_SETTINGS[name].min, max: NUMBER_SETTINGS[name].max })}
      </p>
    );

  const handleSave = async () => {
    const numbers = readNumbers(ALL_NUMBERS);
    if (!numbers) return;

    const newConfig = {
      host,
      port: numbers.port,
      username,
      password,
      ups_name: upsName.trim()
    };
    setConfig(newConfig);
    setRatedPower(numbers.ratedPower);
    setFullLoadRuntime(numbers.fullLoadRuntime);

    setShutdownConfig({
      enabled: shutdownEnabled,
      batteryThreshold: numbers.batteryThreshold,
      runtimeThreshold: numbers.runtimeThreshold,
      stopType,
      delaySeconds: numbers.delaySeconds,
      connectionLostEnabled,
      connectionLostSeconds: numbers.connectionLostSeconds,
    });
    // An unused field keeps the stored value: show that instead of the ignored text.
    setConnectionLostSeconds(String(numbers.connectionLostSeconds));

    toast.success(tr('settings.saved'));
    setOpen(false);
  };

  const handleConnect = async () => {
    const numbers = readNumbers(ALL_NUMBERS);
    if (!numbers) return;

    try {
      const newConfig = {
        host,
        port: numbers.port,
        username,
        password,
        ups_name: upsName.trim()
      };

      // Separate test connection: reads the UPS once (wrong UPS name / ACL / stale driver
      // are reported here) and, if a user name is set, verifies the credentials with LOGIN.
      // Monitoring works without credentials; remote commands need them.
      const result = await invoke<ConnectionTest>("test_nut_connection", { config: newConfig, upsName: newConfig.ups_name });
      const params = { ups: newConfig.ups_name, model: result.model ?? '—', count: result.commands };
      const outcome =
        result.auth.kind === 'ok'
          ? { tone: 'ok' as const, text: tr('test.authOk', params) }
          : result.auth.kind === 'none'
            ? { tone: 'info' as const, text: tr('test.readOnly', params) }
            : {
                tone: 'warn' as const,
                text: tr('test.authRejected', {
                  ...params,
                  // At LOGIN, ACCESS-DENIED means wrong user / password (or a user without rights).
                  reason: result.auth.detail === 'ACCESS-DENIED' ? tr('test.badCredentials') : describeError(tr, result.auth.detail),
                }),
              };
      setTestResult(outcome);

      // App's effect connects and starts polling with the saved shutdown settings.
      setConfig(newConfig);

      if (outcome.tone === 'warn') {
        // Monitoring starts anyway, but keep the dialog open so the credentials can be fixed.
        toast.warning(outcome.text);
      } else {
        toast.success(outcome.text);
        setOpen(false);
      }
    } catch (e) {
      const text = describeError(tr, e);
      setTestResult({ tone: 'warn', text });
      toast.error(text);
    }
  };

  const handleScanNetwork = async () => {
    setIsScanning(true);
    setDiscoveredIps([]);
    try {
      const prefix = host.split('.').slice(0, 3).join('.') || "192.168.1";
      const ips = await invoke<string[]>("scan_nut_network", { subnetPrefix: prefix });
      setDiscoveredIps(ips);
      if (ips.length === 0) {
        toast.info(tr('conn.scanNone', { subnet: prefix }));
      } else {
        toast.success(tr('conn.scanFound', { count: ips.length }));
      }
    } catch (e) {
      toast.error(tr('conn.scanFailed', { error: String(e) }));
    } finally {
      setIsScanning(false);
    }
  };

  const handleFetchUps = async (selectedHost: string) => {
    setHost(selectedHost);
    const numbers = readNumbers(['port']);
    if (!numbers) return;
    setIsFetchingUps(true);
    try {
      const names = await invoke<string[]>("list_ups_on_server", {
        host: selectedHost,
        port: numbers.port
      });
      setUpsNames(names);
      if (names.length > 0) {
        setUpsName(names[0]);
        toast.success(tr('conn.upsListed', { count: names.length }));
      } else {
        toast.info(tr('conn.upsNone'));
      }
    } catch (e) {
      toast.error(tr('conn.upsFetchFailed', { error: describeError(tr, e) }));
    } finally {
      setIsFetchingUps(false);
    }
  };

  const handleCleanup = async () => {
    try {
      const deleted = await invoke<number>('clean_history_data');
      toast.success(tr('data.cleanupDone', { count: deleted }));
    } catch (e) {
      toast.error(tr('data.cleanupFailed', { error: String(e) }));
    }
  };

  const restoreFocusAfterConfirm = (e: Event) => {
    e.preventDefault();
    // Also runs when the confirmation is only hidden: leave the countdown screen alone.
    if (countdown !== null) return;
    // While the settings dialog is open, its focus trap keeps the focus inside it.
    const target = installButtonRef.current ?? (open ? settingsContentRef.current : settingsTriggerRef.current);
    target?.focus();
  };

  return (
    <>
    <Dialog open={open} onOpenChange={setOpen}>
      <DialogTrigger asChild>
        <Button ref={settingsTriggerRef} variant="ghost" size="icon" className="h-7 w-7 hover:bg-muted text-muted-foreground hover:text-foreground transition-colors">
          <Settings className="h-3.5 w-3.5" />
        </Button>
      </DialogTrigger>
      <DialogContent ref={settingsContentRef} className="sm:max-w-[550px] bg-background border-border p-0 gap-0 overflow-hidden shadow-2xl">
        <DialogHeader className="p-4 border-b border-border bg-muted/20">
          <DialogTitle className="text-sm font-bold flex items-center gap-2">
            <Settings className="h-4 w-4 text-primary" />
            {tr('settings.title')}
          </DialogTitle>
        </DialogHeader>

        <div className="flex h-[400px]">
          <div className="w-[140px] border-r border-border bg-muted/10 p-2 flex flex-col gap-1">
            <button
              onClick={() => setActiveTab('general')}
              className={`flex items-center gap-2 px-3 py-2 rounded-md text-[11px] font-bold transition-all ${activeTab === 'general' ? 'bg-primary text-primary-foreground shadow-lg shadow-primary/20' : 'text-muted-foreground hover:bg-muted'}`}
            >
              <LayoutGrid className="h-3.5 w-3.5" />
              {tr('settings.tab.general')}
            </button>
            <button
              onClick={() => setActiveTab('connection')}
              className={`flex items-center gap-2 px-3 py-2 rounded-md text-[11px] font-bold transition-all ${activeTab === 'connection' ? 'bg-primary text-primary-foreground shadow-lg shadow-primary/20' : 'text-muted-foreground hover:bg-muted'}`}
            >
              <Server className="h-3.5 w-3.5" />
              {tr('settings.tab.connection')}
            </button>
            <button
              onClick={() => setActiveTab('shutdown')}
              className={`flex items-center gap-2 px-3 py-2 rounded-md text-[11px] font-bold transition-all ${activeTab === 'shutdown' ? 'bg-primary text-primary-foreground shadow-lg shadow-primary/20' : 'text-muted-foreground hover:bg-muted'}`}
            >
              <Shield className="h-3.5 w-3.5" />
              {tr('settings.tab.shutdown')}
            </button>
            <button
              onClick={() => setActiveTab('appearance')}
              className={`flex items-center gap-2 px-3 py-2 rounded-md text-[11px] font-bold transition-all ${activeTab === 'appearance' ? 'bg-primary text-primary-foreground shadow-lg shadow-primary/20' : 'text-muted-foreground hover:bg-muted'}`}
            >
              <MdPalette className="h-3.5 w-3.5" />
              {tr('settings.tab.appearance')}
            </button>
            <button
              onClick={() => setActiveTab('update')}
              className={`flex items-center gap-2 px-3 py-2 rounded-md text-[11px] font-bold transition-all ${activeTab === 'update' ? 'bg-primary text-primary-foreground shadow-lg shadow-primary/20' : 'text-muted-foreground hover:bg-muted'}`}
            >
              <RefreshCw className="h-3.5 w-3.5" />
              {tr('settings.tab.update')}
            </button>
            <button
              onClick={() => setActiveTab('data')}
              className={`flex items-center gap-2 px-3 py-2 rounded-md text-[11px] font-bold transition-all ${activeTab === 'data' ? 'bg-primary text-primary-foreground shadow-lg shadow-primary/20' : 'text-muted-foreground hover:bg-muted'}`}
            >
              <HardDrive className="h-3.5 w-3.5" />
              {tr('settings.tab.data')}
            </button>
          </div>

          <div className="flex-1 p-6 overflow-y-auto scrollbar-hide">
            {activeTab === 'general' ? (
              <div className="space-y-6">
                <div className="flex items-center justify-between p-3 border border-border rounded-lg bg-muted/5">
                  <div className="space-y-1">
                    <Label className="text-[11px] font-bold uppercase tracking-wider">{tr('settings.autostart')}</Label>
                    <p className="text-[10px] text-muted-foreground">{tr('settings.autostart.desc')}</p>
                    {autostartError && (
                      <p className="text-[10px] leading-snug text-red-500">{tr('settings.autostart.error', { error: autostartError })}</p>
                    )}
                    {!autostartError && autostart?.disabledByUser && (
                      <p className="text-[10px] leading-snug text-amber-600 dark:text-amber-400">{tr('settings.autostart.disabledByUser')}</p>
                    )}
                    {!autostartError && autostart?.stalePath && (
                      <p className="text-[10px] leading-snug text-amber-600 dark:text-amber-400" title={autostart.command ?? ''}>{tr('settings.autostart.stalePath')}</p>
                    )}
                    {autostart && !autostart.supported && (
                      <p className="text-[10px] leading-snug text-muted-foreground">{tr('settings.autostart.unsupported')}</p>
                    )}
                  </div>
                  <div className="flex items-center">
                    <button
                      type="button"
                      role="switch"
                      aria-checked={autostartOn}
                      aria-busy={autostartBusy}
                      aria-label={tr('settings.autostart')}
                      disabled={autostartBusy}
                      onClick={() => toggleAutostart(!autostartOn)}
                      className={`shrink-0 w-9 h-5 rounded-full cursor-pointer transition-colors relative focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary disabled:opacity-50 ${autostartOn ? 'bg-primary' : 'bg-muted dark:bg-zinc-700'}`}
                    >
                      <span className={`absolute top-[2px] left-[2px] bg-white border border-gray-300 rounded-full h-4 w-4 transition-transform duration-200 ${autostartOn ? 'translate-x-full border-white' : ''}`} />
                    </button>
                  </div>
                </div>

                <div className="p-3 border border-border rounded-lg bg-muted/5 space-y-2">
                  <div className="space-y-1">
                    <Label className="text-[11px] font-bold uppercase tracking-wider flex items-center gap-1.5">
                      <Languages className="h-3.5 w-3.5 text-primary" />
                      {tr('settings.language')}
                    </Label>
                    <p className="text-[10px] text-muted-foreground">{tr('settings.language.desc')}</p>
                  </div>
                  <div className="grid grid-cols-2 gap-2">
                    {([{ code: 'system', label: tr('settings.language.system') }, ...LANGUAGES] as { code: LangSetting; label: string }[]).map(({ code, label }) => (
                      <button
                        key={code}
                        onClick={() => setLanguage(code)}
                        className={`p-2 rounded-md border text-xs font-bold transition-all text-left ${language === code ? 'border-primary bg-primary/10 text-primary' : 'border-border hover:bg-muted'}`}
                      >
                        {label}
                      </button>
                    ))}
                  </div>
                </div>
              </div>
            ) : activeTab === 'appearance' ? (
              <div className="space-y-6">
                <div className="flex items-center justify-between gap-4 p-3 border border-border rounded-lg bg-muted/5">
                  <div className="space-y-1">
                    <Label className="text-[11px] font-bold uppercase tracking-wider">{tr('settings.showEmpty')}</Label>
                    <p className="text-[10px] text-muted-foreground leading-snug">{tr('settings.showEmpty.desc')}</p>
                  </div>
                  <button
                    type="button"
                    role="switch"
                    aria-checked={showEmptyMetrics}
                    aria-label={tr('settings.showEmpty')}
                    onClick={() => setShowEmptyMetrics(!showEmptyMetrics)}
                    className={`shrink-0 w-9 h-5 rounded-full cursor-pointer transition-colors relative focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary ${showEmptyMetrics ? 'bg-primary' : 'bg-muted dark:bg-zinc-700'}`}
                  >
                    <span className={`absolute top-[2px] left-[2px] bg-white border border-gray-300 rounded-full h-4 w-4 transition-transform duration-200 ${showEmptyMetrics ? 'translate-x-full border-white' : ''}`} />
                  </button>
                </div>
                <div className="grid gap-4">
                  <div className="space-y-2">
                    <Label className="text-xs font-bold uppercase text-muted-foreground">{tr('settings.theme')}</Label>
                    <div className="grid grid-cols-2 gap-2">
                      <button
                        onClick={() => setTheme('system')}
                        className={`flex items-center gap-2 p-3 rounded-md border text-xs font-bold transition-all ${theme === 'system' ? 'border-primary bg-primary/10 text-primary' : 'border-border hover:bg-muted'}`}
                      >
                        <FaDesktop className="h-4 w-4" />
                        {tr('settings.theme.system')}
                      </button>
                      <button
                        onClick={() => setTheme('light')}
                        className={`flex items-center gap-2 p-3 rounded-md border text-xs font-bold transition-all ${theme === 'light' ? 'border-primary bg-primary/10 text-primary' : 'border-border hover:bg-muted'}`}
                      >
                        <FaSun className="h-4 w-4" />
                        {tr('settings.theme.light')}
                      </button>
                      <button
                        onClick={() => setTheme('dark')}
                        className={`flex items-center gap-2 p-3 rounded-md border text-xs font-bold transition-all ${theme === 'dark' ? 'border-primary bg-primary/10 text-primary' : 'border-border hover:bg-muted'}`}
                      >
                        <FaMoon className="h-4 w-4" />
                        {tr('settings.theme.dark')}
                      </button>
                      <button
                        onClick={() => setTheme('catppuccin')}
                        className={`flex items-center gap-2 p-3 rounded-md border text-xs font-bold transition-all ${theme === 'catppuccin' ? 'border-purple-500 bg-purple-500/10 text-purple-500' : 'border-border hover:bg-muted'} group`}
                      >
                        <FaCat className="h-4 w-4 text-purple-500 group-hover:animate-bounce" />
                        Catppuccin
                      </button>
                      <button
                        onClick={() => setTheme('dracula')}
                        className={`flex items-center gap-2 p-3 rounded-md border text-xs font-bold transition-all ${theme === 'dracula' ? 'border-pink-500 bg-pink-500/10 text-pink-500' : 'border-border hover:bg-muted'} group`}
                      >
                        <FaGhost className="h-4 w-4 text-pink-500 group-hover:animate-pulse" />
                        Dracula
                      </button>
                      <button
                        onClick={() => setTheme('nord')}
                        className={`flex items-center gap-2 p-3 rounded-md border text-xs font-bold transition-all ${theme === 'nord' ? 'border-sky-400 bg-sky-400/10 text-sky-400' : 'border-border hover:bg-muted'} group`}
                      >
                        <FaSnowflake className="h-4 w-4 text-sky-400 group-hover:animate-spin" />
                        Nord
                      </button>
                      <button
                        onClick={() => setTheme('monokai')}
                        className={`flex items-center gap-2 p-3 rounded-md border text-xs font-bold transition-all ${theme === 'monokai' ? 'border-yellow-400 bg-yellow-400/10 text-yellow-400' : 'border-border hover:bg-muted'} group`}
                      >
                        <FaCode className="h-4 w-4 text-yellow-500 group-hover:rotate-12 transition-transform" />
                        Monokai
                      </button>
                      <button
                        onClick={() => setTheme('github-dark')}
                        className={`flex items-center gap-2 p-3 rounded-md border text-xs font-bold transition-all ${theme === 'github-dark' ? 'border-zinc-500 bg-zinc-800 text-white' : 'border-border hover:bg-muted'} group`}
                      >
                        <FaGithub className="h-4 w-4 group-hover:scale-110 transition-transform" />
                        GitHub Dark
                      </button>
                    </div>
                  </div>
                </div>
              </div>
            ) : activeTab === 'update' ? (
              <div className="space-y-6">
                <div className="flex flex-col items-center justify-center py-6 border border-dashed border-border/50 rounded-lg bg-muted/5">
                  <div className="h-12 w-12 bg-primary/10 rounded-full flex items-center justify-center mb-3">
                    <RotateCw className={`h-6 w-6 text-primary ${updateStatus === 'checking' || updateStatus === 'downloading' || updateStatus === 'verifying' || updateStatus === 'installing' ? 'animate-spin' : ''}`} />
                  </div>
                  <h3 className="text-sm font-bold">WinNUT Client v{appVersion}</h3>
                  <p className="text-[10px] text-muted-foreground font-medium uppercase tracking-wider mt-1">
                    {updateStatus === 'idle' && tr('update.idle')}
                    {updateStatus === 'checking' && tr('update.checking')}
                    {updateStatus === 'uptodate' && tr('update.uptodate')}
                    {(updateStatus === 'available' || updateStatus === 'ready') && tr('update.available', { version: newVersion })}
                    {updateStatus === 'downloading' && tr('update.downloading', { progress: updateProgress })}
                    {updateStatus === 'verifying' && tr('update.verifying')}
                    {updateStatus === 'installing' && tr('update.installing')}
                    {updateStatus === 'error' && tr('update.error')}
                  </p>
                </div>

                {updateError && (
                  <div className="p-3 bg-destructive/10 border border-destructive/20 rounded text-[11px] text-destructive font-bold">
                    {tr('update.errorDetail', { error: updateError.step ? tr(`update.step.${updateError.step}`) : updateError.message })}
                  </div>
                )}

                <div className="flex flex-col gap-2">
                  {updateStatus === 'idle' || updateStatus === 'uptodate' || updateStatus === 'error' ? (
                    <Button onClick={checkUpdate} className="w-full text-xs font-bold uppercase tracking-widest h-9">
                      {tr('update.check')}
                    </Button>
                  ) : null}

                  {updateStatus === 'available' && (
                    <Button ref={installButtonRef} onClick={downloadUpdate} className="w-full text-xs font-bold uppercase tracking-widest h-9 shadow-lg shadow-primary/20">
                      <Download className="mr-2 h-3.5 w-3.5" />
                      {tr('update.install', { version: newVersion })}
                    </Button>
                  )}
                </div>
              </div>
            ) : activeTab === 'connection' ? (
              <div className="grid gap-5">
                <div className="grid grid-cols-4 items-start gap-4">
                  <Label htmlFor="host" className="text-right text-[11px] font-bold text-muted-foreground uppercase pt-2">{tr('conn.host')}</Label>
                  <div className="col-span-3 space-y-2">
                    <div className="flex gap-2">
                      <Input id="host" value={host} onChange={(e) => setHost(e.target.value)} placeholder={tr('conn.hostPlaceholder')} className="h-8 text-[11px] bg-muted/20 border-border/50 focus:bg-background transition-all" />
                      <Button
                        variant="secondary"
                        size="sm"
                        onClick={handleScanNetwork}
                        disabled={isScanning}
                        className="h-8 text-[10px] font-bold px-3 shrink-0"
                      >
                        {isScanning ? "..." : tr('conn.scan')}
                      </Button>
                    </div>
                    {discoveredIps.length > 0 && (
                      <div className="flex flex-wrap gap-1 p-1 bg-muted/10 rounded-md border border-border/20">
                        {discoveredIps.map(ip => (
                          <button
                            key={ip}
                            onClick={() => handleFetchUps(ip)}
                            className="px-2 py-0.5 rounded bg-primary/10 hover:bg-primary/20 text-[9px] font-bold text-primary transition-colors"
                          >
                            {ip}
                          </button>
                        ))}
                      </div>
                    )}
                  </div>
                </div>

                <div className="grid grid-cols-4 items-center gap-4">
                  <Label htmlFor="upsname" className="text-right text-[11px] font-bold text-muted-foreground uppercase">{tr('conn.upsName')}</Label>
                  <div className="col-span-3 flex gap-2">
                    {upsNames.length > 0 ? (
                      <select
                        id="upsname"
                        value={upsName}
                        onChange={(e) => setUpsName(e.target.value)}
                        className="flex-1 h-8 bg-muted/20 border border-border/50 rounded-md px-2 text-[11px] font-bold focus:outline-none focus:ring-1 focus:ring-primary"
                      >
                        {upsNames.map(n => <option key={n} value={n}>{n}</option>)}
                      </select>
                    ) : (
                      <Input
                        id="upsname"
                        value={upsName}
                        onChange={(e) => setUpsName(e.target.value)}
                        placeholder={tr('conn.upsNamePlaceholder')}
                        className="flex-1 h-8 text-[11px] bg-muted/20 border-border/50 focus:bg-background transition-all"
                      />
                    )}
                    <Button
                      variant="ghost"
                      size="sm"
                      onClick={() => handleFetchUps(host)}
                      disabled={isFetchingUps || !host}
                      title={tr('conn.fetchUps')}
                      className="h-8 px-2 text-primary hover:bg-primary/10"
                    >
                      {isFetchingUps ? "..." : <Server className="h-3 w-3" />}
                    </Button>
                  </div>
                </div>

                <div className="grid grid-cols-4 items-center gap-4">
                  <Label htmlFor="port" className="text-right text-[11px] font-bold text-muted-foreground uppercase">{tr('conn.port')}</Label>
                  <Input {...numberProps('port')} placeholder="3493" className="col-span-3 h-8 text-[11px] bg-muted/20 border-border/50 focus:bg-background transition-all" />
                  {numberError('port')}
                </div>
                <div className="grid grid-cols-4 items-center gap-4">
                  <Label htmlFor="username" className="text-right text-[11px] font-bold text-muted-foreground uppercase">{tr('conn.user')}</Label>
                  <Input id="username" value={username} onChange={(e) => { setUsername(e.target.value); setTestResult(null); }} placeholder={tr('conn.userPlaceholder')} className="col-span-3 h-8 text-[11px] bg-muted/20 border-border/50 focus:bg-background transition-all" />
                </div>
                <div className="grid grid-cols-4 items-center gap-4">
                  <Label htmlFor="password" className="text-right text-[11px] font-bold text-muted-foreground uppercase">{tr('conn.pass')}</Label>
                  <Input id="password" type="password" value={password} onChange={(e) => { setPassword(e.target.value); setTestResult(null); }} placeholder="••••••••" className="col-span-3 h-8 text-[11px] bg-muted/20 border-border/50 focus:bg-background transition-all" />
                </div>
                <div className="grid grid-cols-4 gap-4 -mt-3">
                  <p className="col-start-2 col-span-3 text-[9px] text-muted-foreground leading-snug">{tr('conn.authHint')}</p>
                  {testResult && (
                    <p
                      role="status"
                      className={`col-start-2 col-span-3 text-[10px] font-medium leading-snug rounded border px-2 py-1.5 ${
                        testResult.tone === 'ok'
                          ? 'border-green-500/30 bg-green-500/10 text-green-600 dark:text-green-400'
                          : testResult.tone === 'info'
                            ? 'border-blue-500/30 bg-blue-500/10 text-blue-600 dark:text-blue-400'
                            : 'border-amber-500/30 bg-amber-500/10 text-amber-700 dark:text-amber-400'
                      }`}
                    >
                      {testResult.text}
                    </p>
                  )}
                </div>
                <div className="grid grid-cols-4 items-center gap-4">
                  <Label htmlFor="rated" className="text-right text-[11px] font-bold text-muted-foreground uppercase">{tr('conn.ratedPower')}</Label>
                  <div className="col-span-3 flex items-center gap-2">
                    <Input {...numberProps('ratedPower')} placeholder={tr('conn.ratedPowerPlaceholder')} className="h-8 text-[11px] bg-muted/20 border-border/50 focus:bg-background transition-all" />
                    <span className="text-[10px] text-muted-foreground font-bold italic">{tr('unit.watt')}</span>
                  </div>
                  {numberError('ratedPower')}
                </div>
                <div className="grid grid-cols-4 items-center gap-4">
                  <Label htmlFor="runtime" className="text-right text-[11px] font-bold text-muted-foreground uppercase">{tr('conn.runtime')}</Label>
                  <div className="col-span-3 flex items-center gap-2">
                    <Input {...numberProps('fullLoadRuntime')} placeholder={tr('conn.runtimePlaceholder')} className="h-8 text-[11px] bg-muted/20 border-border/50 focus:bg-background transition-all" />
                    <span className="text-[10px] text-muted-foreground font-bold italic">{tr('unit.min')}</span>
                  </div>
                  {numberError('fullLoadRuntime')}
                </div>
              </div>
            ) : activeTab === 'data' ? (
              <div className="space-y-6">
                <div className="flex flex-col gap-4">
                  <div className="p-4 bg-muted/10 border border-border rounded-lg space-y-3">
                    <div className="flex items-start gap-3">
                      <div className="p-2 bg-primary/10 rounded-full">
                        <HardDrive className="h-4 w-4 text-primary" />
                      </div>
                      <div className="space-y-1">
                        <h4 className="text-xs font-bold uppercase">{tr('data.title')}</h4>
                        <p className="text-[10px] text-muted-foreground leading-relaxed">
                          {tr('data.desc')}
                          <ul className="list-disc list-inside mt-1 ml-1 opacity-80 text-[10px]">
                            <li>{tr('data.keep1')}</li>
                            <li>{tr('data.keep2')}</li>
                            <li><b>{tr('data.keep3Bold')}</b> {tr('data.keep3Rest')}</li>
                          </ul>
                        </p>
                      </div>
                    </div>

                    <Button
                      onClick={handleCleanup}
                      variant="outline"
                      className="w-full h-8 text-[11px] font-bold uppercase tracking-widest hover:bg-destructive/10 hover:text-destructive border-dashed border-muted-foreground/30"
                    >
                      {tr('data.cleanup')}
                    </Button>
                  </div>
                </div>
              </div>
            ) : (
              <div className="grid gap-5">
                <div className="flex items-center gap-2 mb-2">
                  <input
                    type="checkbox"
                    id="enabled"
                    checked={shutdownEnabled}
                    onChange={(e) => setShutdownEnabled(e.target.checked)}
                    className="h-3.5 w-3.5 rounded border-border bg-muted checked:bg-primary"
                  />
                  <Label htmlFor="enabled" className="text-[11px] font-bold uppercase tracking-wider cursor-pointer">{tr('sd.enable')}</Label>
                </div>
                <div className="grid grid-cols-4 gap-4 -mt-2">
                  <p className="col-start-2 col-span-3 text-[9px] leading-snug text-muted-foreground">{tr('sd.forcedNote')}</p>
                </div>

                <div className="grid grid-cols-4 items-center gap-4">
                  <Label htmlFor="batteryThreshold" className="text-right text-[10px] font-bold text-muted-foreground leading-tight uppercase">{tr('sd.batteryLevel')}</Label>
                  <div className="col-span-3 flex items-center gap-2">
                    <Input {...numberProps('batteryThreshold')} className="h-8 text-[11px] bg-muted/20 border-border/50" />
                    <span className="text-[10px] text-muted-foreground font-bold">%</span>
                  </div>
                  {numberError('batteryThreshold')}
                </div>

                <div className="grid grid-cols-4 items-center gap-4">
                  <Label htmlFor="runtimeThreshold" className="text-right text-[10px] font-bold text-muted-foreground leading-tight uppercase">{tr('sd.runtimeMin')}</Label>
                  <div className="col-span-3 flex items-center gap-2">
                    <Input {...numberProps('runtimeThreshold')} className="h-8 text-[11px] bg-muted/20 border-border/50" />
                    <span className="text-[10px] text-muted-foreground font-bold">{tr('unit.sec')}</span>
                  </div>
                  {numberError('runtimeThreshold')}
                </div>

                <div className="grid grid-cols-4 items-center gap-4">
                  <Label htmlFor="stopType" className="text-right text-[10px] font-bold text-muted-foreground leading-tight uppercase">{tr('sd.action')}</Label>
                  <select
                    id="stopType"
                    value={stopType}
                    onChange={(e) => setStopType(e.target.value as ShutdownType)}
                    className="col-span-3 h-8 bg-muted/20 border border-border/50 rounded-md px-2 text-[11px] font-bold focus:outline-none focus:ring-1 focus:ring-primary"
                  >
                    {(['Shutdown', 'Hibernate', 'Sleep'] as ShutdownType[]).map((action) => (
                      <option key={action} value={action} disabled={!actionAvailable(action) && stopType !== action}>
                        {actionAvailable(action) ? tr(`stopType.${action}`) : tr('sd.unavailable', { action: tr(`stopType.${action}`) })}
                      </option>
                    ))}
                  </select>
                </div>
                {(() => {
                  const notes: { tone: 'warn' | 'info'; text: string }[] = [];
                  if (!actionAvailable(stopType)) notes.push({ tone: 'warn', text: tr('sd.fallback') });
                  if (powerCaps && !powerCaps.hibernate) notes.push({ tone: 'info', text: tr('sd.hibernateOff') });
                  if (powerCaps && !powerCaps.sleep && powerCaps.modernStandby) notes.push({ tone: 'info', text: tr('sd.noSleep') });
                  if (stopType === 'Sleep' && actionAvailable('Sleep')) notes.push({ tone: 'warn', text: tr('sd.sleepRisk') });
                  return notes.length === 0 ? null : (
                    <div className="grid grid-cols-4 gap-4 -mt-2">
                      <div className="col-start-2 col-span-3 space-y-1">
                        {notes.map((n) => (
                          <p key={n.text} className={`text-[9px] leading-snug ${n.tone === 'warn' ? 'text-amber-600 dark:text-amber-400' : 'text-muted-foreground'}`}>
                            {n.text}
                          </p>
                        ))}
                      </div>
                    </div>
                  );
                })()}

                <div className="grid grid-cols-4 items-center gap-4">
                  <Label htmlFor="delaySeconds" className="text-right text-[10px] font-bold text-muted-foreground leading-tight uppercase">{tr('sd.delay')}</Label>
                  <div className="col-span-3 flex items-center gap-2">
                    <Input {...numberProps('delaySeconds')} className="h-8 text-[11px] bg-muted/20 border-border/50" />
                    <span className="text-[10px] text-muted-foreground font-bold">{tr('unit.sec')}</span>
                  </div>
                  {numberError('delaySeconds')}
                </div>

                <div className="flex items-center gap-2">
                  <input
                    type="checkbox"
                    id="connectionLostEnabled"
                    checked={connectionLostEnabled}
                    onChange={(e) => setConnectionLostEnabled(e.target.checked)}
                    className="h-3.5 w-3.5 rounded border-border bg-muted checked:bg-primary"
                  />
                  <Label htmlFor="connectionLostEnabled" className="text-[11px] font-bold uppercase tracking-wider cursor-pointer">{tr('sd.lostEnable')}</Label>
                </div>

                <div className="grid grid-cols-4 items-center gap-4">
                  <Label htmlFor="connectionLostSeconds" className="text-right text-[10px] font-bold text-muted-foreground leading-tight uppercase">{tr('sd.lostWait')}</Label>
                  <div className="col-span-3 flex items-center gap-2">
                    <Input {...numberProps('connectionLostSeconds')} disabled={!connectionLostEnabled} className="h-8 text-[11px] bg-muted/20 border-border/50" />
                    <span className="text-[10px] text-muted-foreground font-bold">{tr('unit.sec')}</span>
                  </div>
                  {numberError('connectionLostSeconds')}
                </div>
                <div className="grid grid-cols-4 gap-4 -mt-2">
                  <p className="col-start-2 col-span-3 text-[9px] leading-snug text-muted-foreground">{tr('sd.lostNote')}</p>
                </div>

                <div className="pt-2">
                  {testCountdown === null ? (
                    <Button
                      variant="destructive"
                      size="sm"
                      className="w-full h-8 text-[10px] font-bold uppercase tracking-widest bg-destructive/80 hover:bg-destructive shadow-lg shadow-destructive/20"
                      onClick={() => {
                        toast(tr('sd.testPrompt', { action: tr(`stopType.${testAction}`) }), {
                          description: tr('sd.testPromptDesc'),
                          action: {
                            label: tr('sd.proceed'),
                            onClick: () => setTestCountdown(15),
                          },
                          cancel: {
                            label: tr('sd.cancel'),
                            onClick: () => console.log("Cancelled"),
                          },
                          duration: 8000,
                        });
                      }}
                    >
                      {tr('sd.testNow', { action: tr(`stopType.${testAction}`) })}
                    </Button>
                  ) : (
                    <Button
                      variant="outline"
                      size="sm"
                      className="w-full h-8 text-[10px] font-bold uppercase tracking-widest border-destructive text-destructive hover:bg-destructive hover:text-white animate-pulse"
                      onClick={() => {
                        setTestCountdown(null);
                        invoke('abort_system_stop').catch(console.error);
                      }}
                    >
                      {tr('sd.cancelTest', { seconds: testCountdown })}
                    </Button>
                  )}
                </div>
              </div>
            )}
          </div>
        </div>

        <DialogFooter className="p-4 border-t border-border bg-muted/5 gap-2">
          <Button variant="outline" size="sm" onClick={() => setOpen(false)} className="h-8 text-[11px] font-bold border-border/60 hover:bg-muted">{tr('settings.cancel')}</Button>
          {activeTab === 'connection' && (
            <Button size="sm" onClick={handleConnect} className="h-8 text-[11px] font-bold bg-zinc-900 text-white dark:bg-zinc-100 dark:text-zinc-900 hover:opacity-90">{tr('settings.testConnect')}</Button>
          )}
          <Button size="sm" onClick={handleSave} className="h-8 text-[11px] font-bold shadow-lg shadow-primary/20">{tr('settings.apply')}</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>

    {/* Outside the settings dialog, so it also appears when that dialog was closed during the download. */}
    {/* Hidden (not discarded) during a shutdown countdown: it would block the "cancel shutdown" overlay. */}
    <Dialog open={updateStatus === 'ready' && countdown === null} onOpenChange={(next) => { if (!next) discardUpdate(); }}>
      <DialogContent
        className="sm:max-w-[420px]"
        onOpenAutoFocus={(e) => { e.preventDefault(); cancelInstallRef.current?.focus(); }}
        onCloseAutoFocus={restoreFocusAfterConfirm}
      >
        <DialogHeader>
          <DialogTitle className="text-sm font-bold">{tr('update.confirm.title', { version: newVersion })}</DialogTitle>
        </DialogHeader>
        {updateNotes.trim() && (
          <div className="min-w-0 space-y-1">
            <h4 className="text-[11px] font-bold text-muted-foreground">{tr('update.confirm.notes')}</h4>
            <div className="max-h-40 overflow-y-auto whitespace-pre-wrap break-words rounded border border-border bg-muted/10 p-2 text-[11px]">
              {updateNotes}
            </div>
          </div>
        )}
        <DialogDescription className="text-[11px]">{tr('update.confirm.warning')}</DialogDescription>
        <DialogFooter className="gap-2">
          <Button ref={cancelInstallRef} variant="outline" size="sm" onClick={discardUpdate} className="h-8 text-[11px] font-bold">{tr('settings.cancel')}</Button>
          <Button size="sm" onClick={installUpdate} className="h-8 text-[11px] font-bold">{tr('update.confirm.install')}</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
    </>
  );
}

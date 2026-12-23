import { create } from 'zustand';
import { createJSONStorage, persist } from 'zustand/middleware';
import { UpsState, UpsData } from '../types/ups';
import { resolveLang } from '../i18n/languages';
import { NUMBER_SETTINGS, repairSettings } from '../lib/numberSetting';

export const useUpsStore = create<UpsState>()(
  persist(
    (set) => ({
      data: null,
      history: [],
      isConnected: false,
      lastUpdated: null,
      error: null,
      ratedPower: NUMBER_SETTINGS.ratedPower.fallback,
      fullLoadRuntime: NUMBER_SETTINGS.fullLoadRuntime.fallback,
      config: null,
      shutdownConfig: {
        enabled: false,
        batteryThreshold: NUMBER_SETTINGS.batteryThreshold.fallback,
        runtimeThreshold: NUMBER_SETTINGS.runtimeThreshold.fallback,
        stopType: 'Shutdown',
        delaySeconds: NUMBER_SETTINGS.delaySeconds.fallback,
        connectionLostEnabled: false,
        connectionLostSeconds: NUMBER_SETTINGS.connectionLostSeconds.fallback,
      },
      supportedCommands: [],
      loginState: null,
      theme: 'system',
      language: 'system',
      showEmptyMetrics: false,

      events: [],

      setUpsData: (data: UpsData) =>
        set((state) => {
          const now = new Date();
          const timeStr = now.toLocaleTimeString(resolveLang(state.language), { hour: '2-digit', minute: '2-digit', second: '2-digit' });

          // 0. Detect status changes for Event Log
          const oldStatus = state.data?.status;
          const newStatus = data.status;
          let newEvents = state.events || [];

          if (oldStatus && oldStatus !== newStatus) {
            const isWarning = newStatus.includes('OB') || newStatus.includes('LB');
            newEvents = [
              {
                id: Math.random().toString(36).substring(2, 9),
                time: timeStr,
                message: `${oldStatus} → ${newStatus}`,
                type: (isWarning ? 'warning' : 'info') as 'warning' | 'info'
              },
              ...newEvents
            ].slice(0, 10); // Keep last 10 events for compactness
          }

          // 1. Calculate Power Watts if missing
          let watts = data.power_watts || 0;
          const nominalWatts = state.ratedPower || 1800;

          if ((!data.power_watts || data.power_watts === 0) && data.ups_load) {
            watts = Math.round(nominalWatts * (data.ups_load / 100));
            data.power_watts = watts;
            if (!data.ups_realpower_nominal) {
              data.ups_realpower_nominal = nominalWatts;
            }
          }

          // 2. Estimate Runtime if missing
          const estMins = state.fullLoadRuntime || 30;
          if (!data.battery_runtime && data.ups_load && data.ups_load > 0) {
            const chargeFactor = (data.battery_charge || 100) / 100;
            const loadFactor = 100 / data.ups_load;
            data.battery_runtime = Math.round((estMins * 60) * loadFactor * chargeFactor);
          }

          const newHistoryItem = {
            time: timeStr,
            load: data.ups_load || 0,
            watts: watts
          };

          const newHistory = [...state.history, newHistoryItem].slice(-60);

          return {
            data,
            history: newHistory,
            events: newEvents,
            lastUpdated: now.getTime(),
          };
        }),
      setError: (error) => set({ error }),
      setConnected: (isConnected) => set({ isConnected }),
      setRatedPower: (watts) => set({ ratedPower: watts }),
      setFullLoadRuntime: (minutes) => set({ fullLoadRuntime: minutes }),
      setConfig: (config) => set({ config }),
      setShutdownConfig: (shutdownConfig) => set({ shutdownConfig }),
      setSupportedCommands: (supportedCommands) => set({ supportedCommands }),
      // The event arrives on every poll: keep the current object when nothing changed.
      setLoginState: (next) =>
        set((state) => {
          const prev = state.loginState;
          const same =
            prev?.kind === next.kind &&
            (prev.kind !== 'rejected' || (next.kind === 'rejected' && prev.detail === next.detail));
          return same ? state : { loginState: next };
        }),
      setTheme: (theme) => set({ theme }),
      setLanguage: (language) => set({ language }),
      setShowEmptyMetrics: (showEmptyMetrics) => set({ showEmptyMetrics }),
      clearEvents: () => set({ events: [] }),
    }),
    {
      name: 'ups-storage',
      // zustand 5.1 defaults to window.localStorage, which the tests (no window) do not have.
      storage: createJSONStorage(() => localStorage),
      // persist merges only the top level: fill shutdownConfig fields an older version did not save.
      // Numbers an older version saved out of range are replaced by the defaults.
      merge: (persisted, current) => {
        const saved = repairSettings(persisted as Partial<UpsState> | undefined);
        return { ...current, ...saved, shutdownConfig: { ...current.shutdownConfig, ...saved?.shutdownConfig } };
      },
      partialize: (state) => ({
        ratedPower: state.ratedPower,
        fullLoadRuntime: state.fullLoadRuntime,
        config: state.config,
        shutdownConfig: state.shutdownConfig,
        events: state.events,
        theme: state.theme,
        language: state.language,
        showEmptyMetrics: state.showEmptyMetrics,
      }),
    }
  )
);

import { useEffect, useRef, useState } from 'react';
import * as DialogPrimitive from '@radix-ui/react-dialog';
import { Dialog, DialogPortal } from './components/ui/dialog';
import { useUpsStore } from './store/upsStore';
import type { LoginState } from './types/ups';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { DashboardView } from './components/dashboard/DashboardView';
import { HistoryCharts } from './components/history/HistoryCharts'; // Review: Create HistoryView wrapper? HistoryCharts is fine for now as it is the view.
import { Header } from './components/layout/Header';
import { useShutdownMonitor, type ShutdownReason } from './hooks/useShutdownMonitor';
import { useUpsData } from './hooks/useUpsData';
import { useNotifications } from './hooks/useNotifications';
import { Toaster, toast } from 'sonner';
import { AlertTriangle } from 'lucide-react';
import { useT, useLang, type TranslationKey } from './i18n';

const COUNTDOWN_BODY: Record<ShutdownReason, TranslationKey> = {
  values: 'shutdown.imminentBody',
  connectionLost: 'shutdown.connectionLostBody',
  forcedShutdown: 'shutdown.forcedBody',
};

export default function App() {
  useUpsData();
  useNotifications();
  const { config, setConnected, setSupportedCommands, shutdownConfig, setError } = useUpsStore();
  const tr = useT();
  const lang = useLang();
  const { countdown, reason } = useShutdownMonitor();
  const countdownRef = useRef<HTMLDivElement>(null);
  const focusBeforeCountdownRef = useRef<HTMLElement | null>(null);
  const [view, setView] = useState<'dashboard' | 'history'>('dashboard');

  // Connect and (re)start polling on mount and whenever the settings change.
  // The backend replaces the previous polling task.
  useEffect(() => {
    // Set by the cleanup: a superseded run must not overwrite the newer one.
    let cancelled = false;
    let stopWaiting: (() => void) | undefined;

    const autoConnect = async () => {
      if (!config?.host) return;
      const upsName = config.ups_name || 'ups';

      const showError = (err: unknown) => {
        console.error("Auto-connect failed:", err);
        // Don't toast here to avoid spam on startup; the header shows the error instead.
        setConnected(false);
        setError(String(err));
      };

      const markConnected = async () => {
        try {
          const cmds = await invoke<string[]>("list_ups_commands", { upsName });
          if (cancelled) return;
          setSupportedCommands(cmds);
        } catch (e) {
          console.warn("Command fetch failed:", e);
        }
        if (!cancelled) setConnected(true);
      };

      try {
        let connected = true;
        try {
          console.log("Auto-connecting to:", config.host);
          await invoke('connect_nut', { config });
        } catch (err) {
          if (cancelled) return;
          connected = false;
          showError(err);
        }
        if (cancelled) return;

        // Also after a failed connect: the backend keeps the config and reconnects,
        // and the new shutdown settings must take effect.
        await invoke('start_background_polling', { upsName, intervalMs: 1000, shutdownConfig });
        if (cancelled) return;

        if (connected) {
          await markConnected();
          return;
        }

        // Offline: finish connecting on the first successful poll.
        let recovered = false;
        const unlisten = await listen('ups-update', () => {
          if (cancelled || recovered) return;
          recovered = true;
          stopWaiting?.();
          stopWaiting = undefined;
          markConnected();
        });
        // The cleanup or the first update may have come before listen() resolved.
        if (cancelled || recovered) unlisten();
        else stopWaiting = unlisten;
      } catch (err) {
        if (!cancelled) showError(err);
      }
    };

    autoConnect();

    return () => {
      cancelled = true;
      stopWaiting?.();
      stopWaiting = undefined;
    };
  }, [config, shutdownConfig]); // Dependencies

  // Login state of the monitoring connection, sent by the backend on every poll.
  useEffect(() => {
    let cancelled = false;
    let unlisten: (() => void) | undefined;

    listen<LoginState>('ups-login', (event) => {
      if (!cancelled) useUpsStore.getState().setLoginState(event.payload);
    })
      .then((stop) => {
        // The cleanup may have run before listen() resolved.
        if (cancelled) stop();
        else unlisten = stop;
      })
      .catch((e) => console.warn('Login state not available:', e));

    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  // Language: <html lang>, and the native tray menu (rendered by the Rust side).
  useEffect(() => {
    document.documentElement.lang = lang;
    invoke('set_tray_labels', {
      show: tr('tray.show'),
      hide: tr('tray.hide'),
      quit: tr('tray.quit'),
    }).catch((e) => console.warn('Tray labels not updated:', e));
  }, [lang, tr]);

  // Theme Management
  const { theme } = useUpsStore();
  useEffect(() => {
    const root = window.document.documentElement;
    root.classList.remove("light", "dark", "theme-catppuccin", "theme-dracula", "theme-nord", "theme-monokai", "theme-github-dark");

    if (theme === "system") {
      const systemTheme = window.matchMedia("(prefers-color-scheme: dark)").matches
        ? "dark"
        : "light";
      root.classList.add(systemTheme);
    } else if (theme === "catppuccin") {
      root.classList.add("dark", "theme-catppuccin");
    } else if (theme === "dracula") {
      root.classList.add("dark", "theme-dracula");
    } else if (theme === "nord") {
      root.classList.add("dark", "theme-nord");
    } else if (theme === "monokai") {
      root.classList.add("dark", "theme-monokai");
    } else if (theme === "github-dark") {
      root.classList.add("dark", "theme-github-dark");
    } else {
      root.classList.add(theme);
    }
  }, [theme]);

  return (
    <div className="h-screen bg-background font-sans text-foreground select-none overflow-hidden flex flex-col border border-border rounded-[2px]">
      <Header view={view} setView={setView} />

      {/* Main Content */}
      <main className="flex-1 flex min-h-0 divide-x divide-border/50 overflow-hidden">
        {view === 'history' ? (
          <div className="flex-1 p-6 overflow-y-auto w-full">
            <HistoryCharts />
          </div>
        ) : (
          <DashboardView />
        )}
      </main>

      {/* Shutdown Countdown Overlay: a modal dialog, so it stacks above any open dialog.
          No onOpenChange: Escape and outside clicks must not close it. */}
      <Dialog open={countdown !== null}>
        <DialogPortal>
          <DialogPrimitive.Overlay className="fixed inset-0 z-50 bg-background/80 backdrop-blur-sm animate-in fade-in duration-300" />
          <DialogPrimitive.Content
            ref={countdownRef}
            role="alertdialog"
            tabIndex={-1}
            className="fixed inset-0 z-50 flex items-center justify-center font-sans select-none outline-none animate-in fade-in duration-300"
            onOpenAutoFocus={(e) => {
              // Focus the container, not the button: Enter or Space typed just before must not cancel.
              e.preventDefault();
              focusBeforeCountdownRef.current = document.activeElement as HTMLElement | null;
              countdownRef.current?.focus();
            }}
            onCloseAutoFocus={(e) => {
              e.preventDefault();
              const previous = focusBeforeCountdownRef.current;
              if (previous?.isConnected) previous.focus();
            }}
          >
            <div className="bg-destructive text-destructive-foreground p-8 rounded-xl shadow-2xl flex flex-col items-center gap-6 max-w-sm border-4 border-white/20 animate-in zoom-in duration-300">
              <div className="p-4 bg-white/10 rounded-full animate-bounce">
                <AlertTriangle className="h-12 w-12 text-white" />
              </div>
              <div className="text-center space-y-2">
                <DialogPrimitive.Title className="text-2xl font-black uppercase tracking-tighter">{tr('shutdown.imminentTitle')}</DialogPrimitive.Title>
                <DialogPrimitive.Description className="text-sm font-medium opacity-90">{reason && tr(COUNTDOWN_BODY[reason])}</DialogPrimitive.Description>
              </div>
              <div className="text-7xl font-black font-mono tracking-tighter bg-white/10 px-8 py-4 rounded-lg">
                {countdown}
              </div>
              <button
                onClick={() => {
                  invoke('abort_system_stop')
                    .then(() => toast.info(tr('shutdown.aborted')))
                    .catch(e => toast.error(tr('shutdown.abortFailed', { error: String(e) })));
                }}
                className="px-4 py-2 bg-white text-destructive font-bold rounded hover:bg-white/90 transition-colors uppercase tracking-widest text-xs"
              >
                {tr('shutdown.cancel')}
              </button>
            </div>
          </DialogPrimitive.Content>
        </DialogPortal>
      </Dialog>
      <Toaster richColors position="top-right" theme="dark" />
    </div>
  );
}

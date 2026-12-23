import { useEffect, useState } from 'react';
import { listen } from '@tauri-apps/api/event';

export type ShutdownReason = 'values' | 'connectionLost' | 'forcedShutdown';

interface ShutdownWarning {
  seconds: number;
  reason: ShutdownReason;
}

export function useShutdownMonitor() {
  const [warning, setWarning] = useState<ShutdownWarning | null>(null);

  useEffect(() => {
    let unlistenWarning: (() => void) | undefined;
    let unlistenCancelled: (() => void) | undefined;

    const setupListeners = async () => {
      unlistenWarning = await listen<ShutdownWarning>('shutdown-warning', (event) => {
        setWarning(event.payload);
      });

      unlistenCancelled = await listen('shutdown-cancelled', () => {
        setWarning(null);
      });
    };

    setupListeners();

    return () => {
      if (unlistenWarning) unlistenWarning();
      if (unlistenCancelled) unlistenCancelled();
    };
  }, []);

  return { countdown: warning?.seconds ?? null, reason: warning?.reason ?? null };
}

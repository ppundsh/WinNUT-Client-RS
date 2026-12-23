import { useState, useCallback, useRef } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen, UnlistenFn } from '@tauri-apps/api/event';

export type UpdateStatus = 'idle' | 'checking' | 'available' | 'downloading' | 'verifying' | 'ready' | 'installing' | 'error' | 'uptodate';

const VERIFY_STEPS = ['minisign', 'sha256', 'approval', 'version'] as const;

export interface UpdateError {
  step: (typeof VERIFY_STEPS)[number] | null;
  message: string;
}

// The rejection value is not guaranteed to have the command error shape.
function toUpdateError(e: unknown): UpdateError {
  const { step, message } = (typeof e === 'object' && e !== null ? e : {}) as { step?: unknown; message?: unknown };
  return {
    step: VERIFY_STEPS.find((s) => s === step) ?? null,
    message: typeof message === 'string' ? message : String(e),
  };
}

export function useUpdater() {
  const [status, setStatus] = useState<UpdateStatus>('idle');
  const [error, setError] = useState<UpdateError | null>(null);
  const [progress, setProgress] = useState<number>(0);
  const [newVersion, setNewVersion] = useState<string | null>(null);
  const [notes, setNotes] = useState('');
  // Set while a verified download awaits the answer. The first answer consumes it, so a click
  // on the closing dialog can neither install twice nor discard what is being installed.
  const awaitingConfirm = useRef(false);
  // A new download must not start before the previous one has been deleted.
  const discarding = useRef<Promise<void>>(Promise.resolve());

  const checkUpdate = useCallback(async () => {
    setStatus('checking');
    setError(null);
    try {
      const update = await invoke<{ version: string; notes: string } | null>('check_update');
      if (update) {
        setNewVersion(update.version);
        setStatus('available');
        console.log(`Update ${update.version} available`);
      } else {
        setStatus('uptodate');
        console.log("App is up to date");
      }
    } catch (e) {
      console.error('Update check failed:', e);
      setStatus('error');
      setError(toUpdateError(e));
    }
  }, []);

  const downloadUpdate = useCallback(async () => {
    setStatus('downloading');
    setProgress(0);
    await discarding.current;
    setError(null);
    let unlisten: UnlistenFn | undefined;
    try {
      unlisten = await listen<number>('update-progress', ({ payload }) => {
        setProgress(payload);
        if (payload >= 100) {
          // A late event must not override the result.
          setStatus((s) => (s === 'downloading' ? 'verifying' : s));
        }
      });
      const update = await invoke<{ version: string; notes: string }>('download_update');
      setNewVersion(update.version);
      setNotes(update.notes);
      awaitingConfirm.current = true;
      setStatus('ready');
    } catch (e) {
      console.error('Download failed:', e);
      setStatus('error');
      setError(toUpdateError(e));
    } finally {
      unlisten?.();
    }
  }, []);

  const installUpdate = useCallback(async () => {
    if (!awaitingConfirm.current) return;
    awaitingConfirm.current = false;
    setStatus('installing');
    try {
      // On success the backend starts the installer and exits the app.
      await invoke('install_update');
    } catch (e) {
      console.error('Install failed:', e);
      setStatus('error');
      setError(toUpdateError(e));
    }
  }, []);

  const discardUpdate = useCallback(() => {
    if (!awaitingConfirm.current) return;
    awaitingConfirm.current = false;
    setStatus('available');
    discarding.current = invoke<void>('discard_update').catch((e) => {
      console.error('Discard failed:', e);
      setStatus((s) => (s === 'available' ? 'error' : s));
      setError(toUpdateError(e));
    });
  }, []);

  return { status, error, progress, newVersion, notes, checkUpdate, downloadUpdate, installUpdate, discardUpdate };
}

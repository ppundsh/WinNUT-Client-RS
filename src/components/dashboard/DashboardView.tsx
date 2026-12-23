import {
  Activity,
  Cpu,
  History as HistoryIcon,
  Sliders,
  Info,
  Settings,
  Database,
} from 'lucide-react';
import { StatusCard } from './StatusCard';
import { buildMetrics } from './metrics';
import { LoadChart } from './LoadChart';
import { BatteryGauge } from './BatteryGauge';
import { PowerStatus } from './PowerStatus';
import { useUpsStore } from '../../store/upsStore';
import { useShutdownMonitor } from '../../hooks/useShutdownMonitor';
import { toast } from 'sonner';
import { invoke } from '@tauri-apps/api/core';
import { useT, hasKey, describeError } from '@/i18n';

export function DashboardView() {
  const { data, history, config, shutdownConfig, events, supportedCommands, showEmptyMetrics, loginState } = useUpsStore();
  const { countdown } = useShutdownMonitor();
  const tr = useT();
  const metrics = buildMetrics(data, tr, showEmptyMetrics);
  // INSTCMD needs a NUT user with instcmd rights; without one the server answers USERNAME-REQUIRED.
  const canControl = !!config?.username?.trim();
  const cmdLabel = (c: string) => {
    const key = `cmd.${c}`;
    return hasKey(key) ? tr(key) : (c.split('.').pop()?.toUpperCase() || c);
  };
  const cmdDescription = (c: string) => {
    const key = `cmd.${c}.desc`;
    return hasKey(key) ? tr(key) : tr('cmd.generic.desc', { cmd: c });
  };
  const eventTypeLabel = (type: string) =>
    type === 'warning' ? tr('events.type.warning') : type === 'error' ? tr('events.type.error') : tr('events.type.info');

  const status = data?.status || "UNKNOWN";

  const login = (() => {
    switch (loginState?.kind) {
      case 'loggedIn':
        return { text: tr('info.login.loggedIn'), color: 'text-green-700 dark:text-green-400', note: null };
      case 'noCredentials':
        return { text: tr('info.login.noCredentials'), color: 'text-muted-foreground', note: tr('info.login.notWaited') };
      case 'rejected':
        return {
          text: tr('info.login.rejected', { reason: loginState.detail }),
          color: 'text-amber-700 dark:text-amber-400',
          note: tr(loginState.detail === 'ACCESS-DENIED' ? 'info.login.accessDenied' : 'info.login.notWaited'),
        };
      case 'noAnswer':
        return { text: tr('info.login.noAnswer'), color: 'text-amber-700 dark:text-amber-400', note: tr('info.login.notWaited') };
      default:
        // No event yet, 'waiting', or 'off' from a poll made before automatic shutdown was enabled.
        return { text: tr('info.login.waiting'), color: 'text-muted-foreground', note: null };
    }
  })();


  return (
    <>
      {/* LEFT: Battery (20%) */}
      <section className="w-[20%] p-4 flex flex-col gap-6 shrink-0 h-full overflow-y-auto scrollbar-hide border-r border-border/10">
        <BatteryGauge
          percentage={data?.battery_charge || 0}
          status={status}
          voltage={data?.battery_voltage}
          runtime={data?.battery_runtime}
        />
        <div className="flex flex-col gap-6">
          <PowerStatus status={status} />

          <div className="pt-4 border-t border-border/20">
            <h3 className="text-[10px] font-bold tracking-[0.2em] text-muted-foreground uppercase mb-3 flex items-center justify-between">
              {tr('events.title')}
              <HistoryIcon className="h-3 w-3 opacity-40" />
            </h3>
            <div className="space-y-2 max-h-[180px] overflow-y-auto scrollbar-hide">
              {events && events.length > 0 ? (
                events.map((evt: any) => (
                  <div key={evt.id} className="flex flex-col gap-0.5 group">
                    <div className="flex items-center justify-between text-[9px] font-bold uppercase tracking-tighter">
                      <span className={evt.type === 'warning' ? 'text-orange-500' : 'text-primary/40'}>{eventTypeLabel(evt.type)}</span>
                      <span className="text-muted-foreground opacity-40">{evt.time}</span>
                    </div>
                    <p className="text-[10px] leading-tight text-foreground/70 group-hover:text-foreground transition-colors">{evt.message}</p>
                  </div>
                ))
              ) : (
                <p className="text-[10px] italic text-muted-foreground/40 text-center py-4">{tr('events.empty')}</p>
              )}
            </div>
          </div>
        </div>
      </section>

      {/* CENTER: Real-time Stats & Chart (50%) */}
      <section className="flex-1 p-4 flex flex-col gap-6 h-full min-w-0">
        <div className="grid grid-cols-2 lg:grid-cols-3 gap-y-4 gap-x-8 shrink-0">
          {metrics.map((m) => (
            <StatusCard
              key={m.id}
              title={m.title}
              value={m.value}
              unit={m.unit}
              icon={m.icon}
              subValue={m.subValue}
              tooltip={m.tooltip}
            />
          ))}
        </div>

        <div className="flex-1 flex flex-col min-h-0 bg-muted/5 rounded-lg p-2 border border-border/5">
          <div className="flex items-center justify-between mb-4">
            <div className="flex items-center gap-2">
              <Activity className="h-3 w-3 text-primary/60" />
              <h3 className="text-[10px] font-bold tracking-[0.2em] text-muted-foreground uppercase">{tr('chart.usageTrend')}</h3>
            </div>
            <div className="flex items-center gap-1.5">
              <span className="relative flex h-1.5 w-1.5">
                <span className="animate-ping absolute inline-flex h-full w-full rounded-full bg-green-400 opacity-75"></span>
                <span className="relative inline-flex rounded-full h-1.5 w-1.5 bg-green-500"></span>
              </span>
              <span className="text-[9px] font-bold text-green-500/80 tracking-widest">{tr('chart.live')}</span>
            </div>
          </div>
          <div className="flex-1 w-full min-h-0">
            <LoadChart data={history} />
          </div>
        </div>
      </section>

      {/* RIGHT: Detailed Info (30%) */}
      <section className="w-[30%] p-4 flex flex-col gap-3 shrink-0 h-full overflow-y-auto bg-muted/10 premium-gradient">
        <h3 className="text-[10px] font-bold tracking-[0.2em] text-muted-foreground uppercase border-b border-border/40 pb-2 mb-1">{tr('info.title')}</h3>

        {/* 1. Automation Status */}
        <div className="space-y-1">
          <h4 className="text-[10px] font-bold text-muted-foreground mb-1 uppercase flex items-center gap-2">
            <Sliders className="h-3 w-3 text-primary/40" />
            {tr('info.automation')}
          </h4>

          <div className="flex items-center justify-between mb-2 px-1">
            <span className="text-[10px] font-medium text-muted-foreground">{tr('info.status')}</span>
            {shutdownConfig.enabled ? (
              <span className="text-[9px] bg-primary/20 text-primary px-1.5 rounded-full font-bold">{tr('info.active')}</span>
            ) : (
              <span className="text-[9px] bg-muted text-muted-foreground px-1.5 rounded-full font-bold">{tr('info.off')}</span>
            )}
          </div>
          <div className="space-y-1 bg-muted/5 p-2 rounded border border-border/10">
            <div className="flex justify-between gap-2 border-b border-border pb-0.5 border-dashed border-border/20">
              <span className="text-[10px] text-muted-foreground">{tr('info.action')}</span>
              <span className="text-[10px] font-bold text-primary">{tr(`stopType.${shutdownConfig.stopType}`)}</span>
            </div>
            <div className="flex justify-between gap-2 border-b border-border pb-0.5 border-dashed border-border/20">
              <span className="text-[10px] text-muted-foreground">{tr('info.threshold')}</span>
              <span className="text-[10px] font-bold">{shutdownConfig.batteryThreshold}% / {shutdownConfig.runtimeThreshold}s</span>
            </div>
            {shutdownConfig.enabled && (
              <div className="border-b pb-0.5 border-dashed border-border/20">
                <div className="flex justify-between gap-2">
                  <span className="text-[10px] text-muted-foreground shrink-0">{tr('info.login')}</span>
                  <span className={`text-[10px] font-bold text-right min-w-0 [overflow-wrap:anywhere] ${login.color}`}>{login.text}</span>
                </div>
                {login.note && (
                  <p className="text-[9px] text-muted-foreground leading-snug [overflow-wrap:anywhere]">{login.note}</p>
                )}
              </div>
            )}
            {countdown !== null && (
              <div className="flex justify-between gap-2 pt-1 border-b border-destructive/20">
                <span className="text-[10px] text-destructive font-bold animate-pulse">{tr('info.countdown')}</span>
                <span className="text-[11px] font-black text-destructive">{countdown}s</span>
              </div>
            )}
          </div>
        </div>

        <div className="h-px bg-border/20 my-1" />

        {/* 2. Sensors (Realtime) */}
        {(data?.ambient_temp || data?.output_current || data?.ups_realpower) && (
          <div className="space-y-1">
            <h4 className="text-[10px] font-bold text-muted-foreground mb-1 uppercase flex items-center gap-2">
              <Activity className="h-3 w-3 text-primary/40" />
              {tr('info.sensors')}
            </h4>
            <div className="grid grid-cols-2 gap-2">
              {data?.ambient_temp && (
                <div className="bg-muted/10 p-2 rounded border border-border/20 flex flex-col items-center">
                  <span className="text-[9px] text-muted-foreground uppercase font-bold text-center w-full border-b border-border/10 mb-1 pb-1">{tr('info.temp')}</span>
                  <span className="text-sm font-bold text-foreground">{data.ambient_temp}°C</span>
                </div>
              )}
              {data?.output_current && (
                <div className="bg-muted/10 p-2 rounded border border-border/20 flex flex-col items-center">
                  <span className="text-[9px] text-muted-foreground uppercase font-bold text-center w-full border-b border-border/10 mb-1 pb-1">{tr('info.current')}</span>
                  <span className="text-sm font-bold text-foreground">{data.output_current}A</span>
                </div>
              )}
              {data?.ups_realpower && (
                <div className="bg-muted/10 p-2 rounded border border-border/20 flex flex-col items-center">
                  <span className="text-[9px] text-muted-foreground uppercase font-bold text-center w-full border-b border-border/10 mb-1 pb-1">{tr('info.realPower')}</span>
                  <span className="text-sm font-bold text-foreground">{data.ups_realpower}W</span>
                </div>
              )}
            </div>
            <div className="h-px bg-border/20 my-1" />
          </div>
        )}

        {/* 3. Identity */}
        <div className="space-y-1">
          <h4 className="text-[10px] font-bold text-muted-foreground mb-1 uppercase flex items-center gap-2">
            <Info className="h-3 w-3 text-primary/40" />
            {tr('info.identity')}
          </h4>
          <dl className="space-y-1 px-1">
            <div className="flex justify-between gap-2 border-b border-border/10 pb-1 hover:bg-muted/5 px-1 rounded"><dt className="text-[10px] text-muted-foreground">{tr('info.manufacturer')}</dt><dd className="text-[10px] font-semibold text-right truncate text-foreground/90">{data?.ups_mfr || "--"}</dd></div>
            <div className="flex justify-between gap-2 border-b border-border/10 pb-1 hover:bg-muted/5 px-1 rounded"><dt className="text-[10px] text-muted-foreground">{tr('info.model')}</dt><dd className="text-[10px] font-semibold text-right truncate text-foreground/90">{data?.ups_model || "--"}</dd></div>
            <div className="flex justify-between gap-2 border-b border-border/10 pb-1 hover:bg-muted/5 px-1 rounded"><dt className="text-[10px] text-muted-foreground">{tr('info.serial')}</dt><dd className="text-[10px] font-semibold text-right truncate text-foreground/90">{data?.ups_serial || "--"}</dd></div>
            <div className="flex justify-between gap-2 border-b border-border/10 pb-1 hover:bg-muted/5 px-1 rounded"><dt className="text-[10px] text-muted-foreground">{tr('info.firmware')}</dt><dd className="text-[10px] font-semibold text-right truncate text-foreground/90">{data?.ups_firmware || "--"}</dd></div>
          </dl>
        </div>

        <div className="h-px bg-border/20 my-1" />

        {/* 4. Service */}
        <div className="space-y-1">
          <h4 className="text-[10px] font-bold text-muted-foreground mb-1 uppercase flex items-center gap-2">
            <Settings className="h-3 w-3 text-primary/40" />
            {tr('info.service')}
          </h4>
          <dl className="space-y-1 px-1">
            <div className="flex justify-between gap-2 border-b border-border/10 pb-1 px-1"><dt className="text-[10px] text-muted-foreground">{tr('info.driver')}</dt><dd className="text-[10px] font-medium">{data?.driver_name || "--"}</dd></div>
            <div className="flex justify-between gap-2 border-b border-border/10 pb-1 px-1"><dt className="text-[10px] text-muted-foreground">{tr('info.version')}</dt><dd className="text-[10px] font-medium">{data?.driver_version || "--"}</dd></div>
            <div className="flex justify-between gap-2 border-b border-border/10 pb-1 px-1"><dt className="text-[10px] text-muted-foreground">{tr('info.beeper')}</dt><dd className="text-[10px] font-medium capitalize">{data?.ups_beeper_status || "--"}</dd></div>
          </dl>
        </div>

        <div className="h-px bg-border/20 my-1" />

        {/* 5. Extended Info (Detailed) */}
        {data?.extended_vars && Object.keys(data.extended_vars).length > 0 && (
          <div className="space-y-1">
            <h4 className="text-[10px] font-bold text-muted-foreground mb-1 uppercase flex items-center gap-2">
              <Database className="h-3 w-3 text-primary/40" />
              {tr('info.extended')}
            </h4>
            <div className="space-y-3 px-1">
              {/* Group variables by prefix for cleaner display */}
              {(() => {
                const groups: Record<string, [string, string][]> = {};
                Object.entries(data.extended_vars).sort().forEach(([key, value]) => {
                  const prefix = key.includes('.') ? key.split('.')[0] : 'other';
                  if (!groups[prefix]) groups[prefix] = [];
                  groups[prefix].push([key, value]);
                });

                return Object.entries(groups).map(([prefix, vars]) => (
                  <div key={prefix} className="space-y-1">
                    <h5 className="text-[9px] font-black text-primary/60 uppercase tracking-widest border-b border-white/5 pb-0.5 mb-1">{prefix}</h5>
                    {vars.map(([key, value]) => (
                      <div key={key} className="flex items-center justify-between gap-2 group hover:bg-white/5 rounded px-1 -mx-1 transition-colors">
                        <dt className="text-[9px] text-muted-foreground font-mono truncate opacity-70 group-hover:opacity-100 transition-opacity" title={key}>
                          {key.split('.').slice(1).join('.')}
                        </dt>
                        <dd className="text-[10px] font-bold text-foreground text-right truncate" title={value}>{value}</dd>
                      </div>
                    ))}
                  </div>
                ));
              })()}
            </div>
            <div className="h-px bg-border/20 my-1" />
          </div>
        )}

        {/* 6. Remote Control (Dangerous - Bottom) */}
        {supportedCommands.length > 0 && (
          <div className="space-y-1 pb-4">
            <h4 className="text-[10px] font-bold text-muted-foreground mb-1 uppercase flex items-center gap-2">
              <Cpu className="h-3 w-3 text-primary/40" />
              {tr('info.remoteControl')}
            </h4>
            {!canControl && (
              <p className="text-[9px] text-muted-foreground leading-snug">{tr('remote.needAuth')}</p>
            )}
            <div className="grid grid-cols-2 gap-2 pt-1">
              {supportedCommands
                .filter(c => c.includes('beeper') || c.includes('test') || c.includes('shutdown') || c.includes('load'))
                // beeper.on / beeper.off are deprecated NUT aliases of beeper.enable / beeper.disable.
                .filter(c => !(c === 'beeper.off' && supportedCommands.includes('beeper.disable')) && !(c === 'beeper.on' && supportedCommands.includes('beeper.enable')))
                .map(cmd => {
                const isDangerous = cmd.startsWith('shutdown') || cmd.includes('load.off');

                return (
                  <button
                    key={cmd}
                    disabled={!canControl}
                    title={canControl ? cmdDescription(cmd) : tr('remote.needAuth')}
                    onClick={async () => {
                      if (isDangerous) {
                        const confirmed = confirm(tr('cmd.confirmDangerous', { cmd }));
                        if (!confirmed) return;
                      }
                      try {
                        await invoke("run_ups_command", {
                          upsName: config?.ups_name || "ups",
                          command: cmd
                        });
                        toast.success(tr('cmd.sent', { name: cmdLabel(cmd) }));
                      } catch (e) {
                        toast.error(tr('cmd.failed', { error: describeError(tr, e) }));
                      }
                    }}
                    className={`px-2 py-1.5 rounded-md border text-[9px] font-bold transition-all text-center uppercase tracking-tighter disabled:opacity-40 disabled:pointer-events-none ${isDangerous
                      ? 'bg-destructive/10 border-destructive/30 text-destructive hover:bg-destructive/20 shadow-sm'
                      : 'bg-zinc-900/5 dark:bg-white/5 border-border hover:bg-primary/10 hover:border-primary/40 text-foreground/70 hover:text-primary shadow-sm'
                      }`}
                  >
                    {cmdLabel(cmd)}
                  </button>
                );
              })}
            </div>
          </div>
        )}
      </section>
    </>
  );
}

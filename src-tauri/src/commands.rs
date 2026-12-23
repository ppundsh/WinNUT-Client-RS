use crate::nut::client::{LoginState, NutClient};
use crate::nut::models::{NutConfig, UpsData};
use crate::shutdown::{forced_shutdown, Clock, Now, Reason, ShutdownConfig, ShutdownTracker, Step};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, State};
use tokio::sync::Mutex;

use log::{error, info, warn};

// We need a thread-safe wrapper for the client
pub struct NutState(pub Arc<Mutex<Option<NutClient>>>, pub ConnectOrder);

/// Order of the [`connect_nut`] calls. An attempt can take seconds, so one started with older
/// settings may finish after a newer one and must not replace its client.
#[derive(Default)]
pub struct ConnectOrder(AtomicU64);

impl ConnectOrder {
    /// Takes the number of a new attempt.
    fn start(&self) -> u64 {
        self.0.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Puts `value` into `slot` unless a newer attempt than `ticket` has started, in which case
    /// it is handed back. The caller holds the lock of `slot`.
    fn store<T>(&self, ticket: u64, slot: &mut Option<T>, value: T) -> Result<(), T> {
        if self.0.load(Ordering::SeqCst) != ticket {
            return Err(value);
        }
        *slot = Some(value);
        Ok(())
    }
}
pub struct DbState(pub Arc<Mutex<Option<crate::db::NutDB>>>);

#[derive(Default)]
pub struct ShutdownState(pub Arc<Mutex<Countdown>>);

/// The tracker and the clock that drives it. The clock outlives a polling task, so that no time
/// is lost when polling is started again.
#[derive(Default)]
pub struct Countdown {
    tracker: ShutdownTracker,
    clock: Clock,
    /// The UPS that was polled last, see [`NutClient::source`].
    source: Option<String>,
}

impl Countdown {
    /// Takes note of the UPS that was just polled (`None` without a client), advances the clock
    /// and returns the seconds to pass on to the tracker.
    fn tick(&mut self, source: Option<String>) -> u64 {
        if let Some(source) = source {
            if self.source.as_ref().is_some_and(|last| *last != source) {
                self.tracker.outdate();
            }
            self.source = Some(source);
        }
        let elapsed = self.clock.step(Now::read());
        if elapsed.slept {
            if self.tracker.is_counting() {
                info!("The computer was asleep. The countdown waits for a new reading.");
            }
            self.tracker.outdate();
        }
        elapsed.seconds
    }
}

/// Handle of the running background polling task. Starting polling again (e.g. after
/// "Apply Settings") aborts the previous task, so there is never more than one poller
/// evaluating shutdown conditions at the same time.
#[derive(Default)]
pub struct PollingState(pub std::sync::Mutex<Option<tokio::task::AbortHandle>>);

/// Native tray menu items, kept so their labels can follow the UI language.
pub struct TrayMenuState {
    pub show: tauri::menu::MenuItem<tauri::Wry>,
    pub hide: tauri::menu::MenuItem<tauri::Wry>,
    pub quit: tauri::menu::MenuItem<tauri::Wry>,
}

/// Updates the tray menu labels (called by the frontend when the language changes).
#[tauri::command]
pub fn set_tray_labels(
    tray: State<'_, TrayMenuState>,
    show: String,
    hide: String,
    quit: String,
) -> Result<(), String> {
    let clean = |s: String| -> String { s.chars().filter(|c| !c.is_control()).take(64).collect() };
    tray.show.set_text(clean(show)).map_err(|e| e.to_string())?;
    tray.hide.set_text(clean(hide)).map_err(|e| e.to_string())?;
    tray.quit.set_text(clean(quit)).map_err(|e| e.to_string())?;
    Ok(())
}

/// Creates a simple 32x32 solid color circle icon programmatically
fn create_status_icon(r: u8, g: u8, b: u8) -> tauri::image::Image<'static> {
    let size = 32;
    let mut rgba = vec![0u8; size * size * 4];
    let center = size as f32 / 2.0;
    let radius = size as f32 / 2.0 - 2.0;

    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 - center + 0.5;
            let dy = y as f32 - center + 0.5;
            let dist_sq = dx * dx + dy * dy;

            if dist_sq <= radius * radius {
                let idx = (y * size + x) * 4;
                rgba[idx] = r;
                rgba[idx + 1] = g;
                rgba[idx + 2] = b;
                rgba[idx + 3] = 255; // Alpha
            }
        }
    }
    tauri::image::Image::new_owned(rgba, size as u32, size as u32)
}

#[tauri::command]
pub async fn connect_nut(state: State<'_, NutState>, config: NutConfig) -> Result<String, String> {
    let ticket = state.1.start();
    let mut client = NutClient::new(config);
    let result = client.connect().await;
    // Kept even if the connection failed: the background polling reconnects with it, and it
    // must not go on using the previous settings.
    let stored = state.1.store(ticket, &mut *state.0.lock().await, client);
    let superseded = stored.is_err();
    if let Err(mut old) = stored {
        // Outside the lock: the LOGOUT must not delay the polling.
        let _ = old.disconnect().await;
    }
    match result {
        Ok(_) if superseded => Err("Superseded by newer connection settings".to_string()),
        Ok(_) => Ok("Connected".to_string()),
        Err(e) => Err(format!("Connection failed: {e}")),
    }
}

/// Outcome of the credential check in [`test_nut_connection`].
#[derive(serde::Serialize, Debug)]
#[serde(tag = "kind", content = "detail", rename_all = "camelCase")]
pub enum AuthCheck {
    /// No user name configured: read-only monitoring, remote commands unavailable.
    None,
    /// The server accepted the user name / password.
    Ok,
    /// The server rejected them; carries the NUT error code or the failure text.
    Rejected(String),
}

#[derive(serde::Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionTest {
    pub model: Option<String>,
    pub status: String,
    pub commands: usize,
    pub auth: AuthCheck,
}

/// "Test & Connect": reads the UPS once on a separate connection and, if a user name is
/// configured, checks the credentials. Monitoring works without credentials; remote commands
/// (INSTCMD) need them.
#[tauri::command]
pub async fn test_nut_connection(config: NutConfig, ups_name: String) -> Result<ConnectionTest, String> {
    let has_user = config.username.as_deref().is_some_and(|u| !u.trim().is_empty());
    let mut client = NutClient::new(config);
    client
        .connect()
        .await
        .map_err(|e| format!("Connection failed: {e}"))?;
    let data = client
        .get_ups_data(&ups_name)
        .await
        .map_err(|e| format!("Failed to get data: {e}"))?;
    let commands = client.list_ups_commands(&ups_name).await.map(|c| c.len()).unwrap_or(0);
    let auth = if has_user {
        match client.check_login(&ups_name).await {
            Ok(None) => AuthCheck::Ok,
            Ok(Some(code)) => AuthCheck::Rejected(code),
            Err(e) => AuthCheck::Rejected(e.to_string()),
        }
    } else {
        AuthCheck::None
    };
    let _ = client.disconnect().await;
    Ok(ConnectionTest {
        model: data.ups_model.clone().or(data.ups_mfr.clone()),
        status: data.status,
        commands,
        auth,
    })
}

/// Payload of the `shutdown-warning` event.
#[derive(serde::Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct ShutdownWarning {
    seconds: u64,
    reason: Reason,
}

/// Turns a [`Step`] into events and performs the stop action. Called with the tracker locked, so
/// that the events cannot interleave with those of [`abort_system_stop`].
fn apply_step(app: &AppHandle, tracker: &ShutdownTracker, step: Step, clear_reason: &str) {
    let warn_screen = |seconds| {
        // Always there with a countdown on the screen.
        if let Some(reason) = tracker.reason() {
            let _ = app.emit("shutdown-warning", ShutdownWarning { seconds, reason });
        }
    };
    match step {
        Step::Warn(remaining) => warn_screen(remaining),
        Step::Execute(action) => {
            warn_screen(0);
            info!("Countdown reached 0. Executing system stop: {}", action);
            // No logout: the server goes on waiting until it sees the connection end.
            tokio::spawn(async move {
                if let Err(e) = trigger_system_stop(action, 0).await {
                    error!("CRITICAL: Failed to execute system stop: {}", e);
                }
            });
        }
        Step::Clear => {
            info!("{clear_reason}");
            let _ = app.emit("shutdown-cancelled", ());
        }
        Step::Nothing => {}
    }
}

/// Writes a change of the login state to the log.
fn log_login_state(state: &LoginState) {
    const NOT_WAITED_FOR: &str = "the server does not wait for this computer during a shutdown";
    match state {
        LoginState::Off => {}
        LoginState::LoggedIn => info!(
            "Logged in to the NUT server: it waits for this computer during a forced shutdown."
        ),
        LoginState::NoCredentials => {
            info!("Not logged in without a user name and password: {NOT_WAITED_FOR}.")
        }
        LoginState::Waiting => info!("Not logged in to the NUT server yet: {NOT_WAITED_FOR}."),
        LoginState::Rejected(code) => {
            warn!("The NUT server rejected the login ({code}): {NOT_WAITED_FOR}.")
        }
        LoginState::NoAnswer => {
            warn!("No answer to the login from the NUT server: {NOT_WAITED_FOR}.")
        }
    }
}

#[tauri::command]
#[allow(clippy::too_many_arguments)] // Tauri injects each State<> as its own argument.
pub async fn start_background_polling(
    app: AppHandle,
    state: State<'_, NutState>,
    db_state: State<'_, DbState>,
    shutdown_state: State<'_, ShutdownState>,
    polling_state: State<'_, PollingState>,
    ups_name: String,
    interval_ms: u64,
    shutdown_config: ShutdownConfig,
) -> Result<(), String> {
    // Never poll faster than 500 ms or slower than 1 min.
    let interval_ms = interval_ms.clamp(500, 60_000);
    let state_arc = state.0.clone();
    let db_arc = db_state.0.clone();
    let shutdown_arc = shutdown_state.0.clone();

    info!(
        "Starting background polling for {} with interval {}ms",
        ups_name, interval_ms
    );
    info!("Shutdown Config: {:?}", shutdown_config);

    // Spawn a background task (replacing any previous one).
    let task = tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_millis(interval_ms));
        let mut last_log_time = std::time::Instant::now();
        let mut last_logged_data: Option<UpsData> = None;
        let mut first_run = true;
        let mut last_login: Option<LoginState> = None;

        loop {
            interval.tick().await;

            // The lock is taken for the poll, and again for the login after the reading has been
            // handled: a login without an answer must not delay the shutdown decision. The poll
            // and the login together end within 10 seconds.
            let not_logged_in = if shutdown_config.enabled {
                LoginState::Waiting
            } else {
                LoginState::Off
            };
            let (source, data_result) = {
                let mut guard = state_arc.lock().await;
                if let Some(client) = guard.as_mut() {
                    let source = client.source(&ups_name);
                    (Some(source), client.poll(&ups_name).await)
                } else {
                    (None, Err("Not connected".to_string()))
                }
            };
            let read = data_result.is_ok();

            match data_result {
                Ok(data) => {
                    if let Err(e) = app.emit("ups-update", &data) {
                        error!("Failed to emit ups-update: {e}");
                    }

                    // --- Shutdown Logic ---
                    // Also called while the feature is disabled, so that it clears the screen.
                    {
                        let mut countdown = shutdown_arc.lock().await;
                        let elapsed_sec = countdown.tick(source.clone());
                        let was_counting = countdown.tracker.is_counting();
                        let old_reason = countdown.tracker.reason();
                        let step = countdown.tracker.reading(
                            data.battery_charge,
                            data.battery_runtime,
                            &data.status,
                            &shutdown_config,
                            elapsed_sec,
                        );

                        let started =
                            !was_counting && matches!(step, Step::Warn(_) | Step::Execute(_));
                        let reason = countdown.tracker.reason();
                        // The values can keep a countdown going that something else started.
                        let taken_over =
                            was_counting && reason == Some(Reason::Values) && old_reason != reason;
                        // A request of the server can also take over a running countdown.
                        if reason == Some(Reason::ForcedShutdown)
                            && (started || old_reason != reason)
                        {
                            info!("Shutdown Triggered! The server requests a shutdown (FSD).");
                        } else if started || taken_over {
                            let event = if started {
                                "Shutdown Triggered!"
                            } else {
                                "The countdown goes on because of the values."
                            };
                            info!(
                                "{event} Battery: {}%, Runtime: {}s",
                                data.battery_charge.unwrap_or(100.0),
                                data.battery_runtime.unwrap_or(f64::MAX)
                            );
                        }

                        let clear_reason = if !shutdown_config.enabled {
                            "Automatic shutdown disabled. Countdown cleared."
                        } else {
                            match old_reason {
                                Some(Reason::ConnectionLost) => {
                                    "Connection restored. Shutdown cancelled."
                                }
                                // The request is still there after the stop it led to.
                                Some(Reason::ForcedShutdown) if !was_counting => {
                                    "System stop already requested. Countdown cleared."
                                }
                                // Still requested: the countdown was for an outdated request.
                                Some(Reason::ForcedShutdown) if forced_shutdown(&data.status) => {
                                    "The shutdown request is from before a sleep or from another UPS. Shutdown cancelled."
                                }
                                Some(Reason::ForcedShutdown) => {
                                    "The server withdrew its shutdown request. Shutdown cancelled."
                                }
                                _ => "Power conditions restored. Shutdown cancelled.",
                            }
                        };
                        apply_step(&app, &countdown.tracker, step, clear_reason);
                    }

                    // Log to DB Logic
                    // "The Digital Observer" Strategy:
                    // 1. Status Change: Log always.
                    // 2. Volatility Velocity: Log if input voltage changes fast (> 0.5V/s).
                    // 3. Load/Battery: Log if change > 5% / 2%.
                    // 4. Heartbeat: Log every 10 minutes (600s) to keep the chart alive during stability.

                    let current_status = data.status.clone();
                    let mut significant_event = false;

                    if let Some(last) = last_logged_data.as_ref() {
                        if last.status != current_status {
                            significant_event = true;
                        } else {
                            // Calculate Volatility Velocity
                            // How much did it change per second?
                            let time_delta = last_log_time.elapsed().as_secs_f64().max(1.0);

                            let v_now = data.input_voltage.unwrap_or(0.0);
                            let v_last = last.input_voltage.unwrap_or(0.0);
                            let v_velocity = (v_now - v_last).abs() / time_delta;

                            // 0.5V per second is a "spike" or "sag" even if small amplitude
                            if v_velocity > 0.5 {
                                significant_event = true;
                            }

                            // Load Change > 5% (Significant load switch)
                            let l_diff =
                                (data.ups_load.unwrap_or(0.0) - last.ups_load.unwrap_or(0.0)).abs();
                            if l_diff > 5.0 {
                                significant_event = true;
                            }

                            // Battery Change > 2% (Charging/Discharging)
                            let b_diff = (data.battery_charge.unwrap_or(0.0)
                                - last.battery_charge.unwrap_or(0.0))
                            .abs();
                            if b_diff > 2.0 {
                                significant_event = true;
                            }
                        }
                    } else {
                        significant_event = true; // First run
                    }

                    let should_log =
                        first_run || last_log_time.elapsed().as_secs() >= 600 || significant_event;

                    if should_log {
                        let db_guard = db_arc.lock().await;
                        if let Some(db) = db_guard.as_ref() {
                            let entry = crate::db::HistoryEntry {
                                id: None,
                                timestamp: std::time::SystemTime::now()
                                    .duration_since(std::time::UNIX_EPOCH)
                                    .unwrap()
                                    .as_secs(),
                                input_voltage: data.input_voltage,
                                output_voltage: data.output_voltage,
                                load_percent: data.ups_load,
                                battery_charge: data.battery_charge,
                                status: data.status.clone(),
                            };
                            if let Err(e) = db.insert_entry(&entry) {
                                error!("Failed to log history: {}", e);
                            } else {
                                last_log_time = std::time::Instant::now();
                                last_logged_data = Some(data.clone());

                                // Prune once a day (approx check)
                                if first_run {
                                    if let Err(e) = db.prune_old_data(365) {
                                        error!("Failed to prune old data: {}", e);
                                    }
                                }
                                first_run = false;
                            }
                        }
                    }

                    if let Some(tray) = app.tray_by_id("main") {
                        let icon = if data.status.contains("LB") {
                            create_status_icon(239, 68, 68) // Red
                        } else if data.status.contains("OB") {
                            create_status_icon(249, 115, 22) // Orange
                        } else {
                            create_status_icon(34, 197, 94) // Green
                        };
                        let _ = tray.set_icon(Some(icon));
                    }
                }
                Err(e) => {
                    warn!("UPS poll failed: {}", e);
                    let _ = app.emit("ups-error", e);

                    // A running countdown goes on without readings.
                    let mut countdown = shutdown_arc.lock().await;
                    let elapsed_sec = countdown.tick(source.clone());
                    let was_counting = countdown.tracker.is_counting();
                    let step = countdown.tracker.no_reading(&shutdown_config, elapsed_sec);
                    // Without a reading only a lost connection starts a countdown.
                    if !was_counting && matches!(step, Step::Warn(_) | Step::Execute(_)) {
                        info!("Shutdown Triggered! Connection lost while the UPS was on battery.");
                    }
                    let clear_reason = if !shutdown_config.enabled {
                        "Automatic shutdown disabled. Countdown cleared."
                    } else if was_counting {
                        "Shutdown on a lost connection disabled. Countdown cleared."
                    } else {
                        "No UPS reading after the system stop request. Countdown cleared."
                    };
                    apply_step(&app, &countdown.tracker, step, clear_reason);
                }
            }

            // Only after a reading, and only with the client that it came from.
            let login = if read {
                let mut guard = state_arc.lock().await;
                match guard.as_mut() {
                    Some(client) if source == Some(client.source(&ups_name)) => {
                        client.keep_login(&ups_name, shutdown_config.enabled).await
                    }
                    _ => not_logged_in,
                }
            } else {
                not_logged_in
            };
            if let Err(e) = app.emit("ups-login", &login) {
                error!("Failed to emit ups-login: {e}");
            }
            if last_login.as_ref() != Some(&login) {
                log_login_state(&login);
                last_login = Some(login);
            }
        }
    });

    let previous = polling_state
        .0
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .replace(task.abort_handle());
    if let Some(old) = previous {
        info!("Stopping previous polling task");
        old.abort();
    }

    Ok(())
}

#[cfg(target_os = "windows")]
fn acquire_shutdown_privilege() -> Result<(), String> {
    use windows::Win32::Foundation::{FALSE, HANDLE, LUID};
    use windows::Win32::Security::{
        AdjustTokenPrivileges, LookupPrivilegeValueW, LUID_AND_ATTRIBUTES, SE_PRIVILEGE_ENABLED,
        SE_SHUTDOWN_NAME, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    unsafe {
        let mut token: HANDLE = HANDLE::default();
        if OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        )
        .is_err()
        {
            return Err("Failed to open process token".to_string());
        }

        let mut luid = LUID::default();
        if LookupPrivilegeValueW(None, SE_SHUTDOWN_NAME, &mut luid).is_err() {
            return Err("Failed to lookup privilege".to_string());
        }

        let tp = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: luid,
                Attributes: SE_PRIVILEGE_ENABLED,
            }],
        };

        if AdjustTokenPrivileges(token, FALSE, Some(&tp), 0, None, None).is_err() {
            return Err("Failed to adjust token privileges".to_string());
        }
    }
    Ok(())
}

/// Which stop actions this PC supports (Settings › Shutdown only offers these).
#[derive(serde::Serialize, Debug, Clone, Copy, Default)]
#[serde(rename_all = "camelCase")]
pub struct PowerCapabilities {
    /// S1–S3 sleep is available (SetSuspendState can put the PC to sleep).
    pub sleep: bool,
    /// S4 is supported and hibernation is enabled (hiberfil.sys exists).
    pub hibernate: bool,
    /// Modern Standby (S0 low-power idle) PC; these usually have no S3 sleep.
    pub modern_standby: bool,
}

#[tauri::command]
pub fn get_power_capabilities() -> PowerCapabilities {
    power_capabilities()
}

#[cfg(target_os = "windows")]
fn power_capabilities() -> PowerCapabilities {
    use windows::Win32::System::Power::{GetPwrCapabilities, SYSTEM_POWER_CAPABILITIES};
    let mut caps = SYSTEM_POWER_CAPABILITIES::default();
    if !unsafe { GetPwrCapabilities(&mut caps) }.as_bool() {
        return PowerCapabilities::default();
    }
    PowerCapabilities {
        sleep: caps.SystemS1.as_bool() || caps.SystemS2.as_bool() || caps.SystemS3.as_bool(),
        hibernate: caps.SystemS4.as_bool() && caps.HiberFilePresent.as_bool(),
        modern_standby: caps.AoAc.as_bool(),
    }
}

#[cfg(not(target_os = "windows"))]
fn power_capabilities() -> PowerCapabilities {
    PowerCapabilities::default()
}

#[cfg(target_os = "windows")]
fn initiate_shutdown(delay_sec: u64) -> Result<(), String> {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Foundation::{FALSE, TRUE};
    use windows::Win32::System::Shutdown::{
        InitiateSystemShutdownExW, SHTDN_REASON_FLAG_PLANNED, SHTDN_REASON_MAJOR_OTHER,
        SHTDN_REASON_MINOR_OTHER,
    };
    let msg = HSTRING::from("UPS Shutdown Triggered");
    let reason = SHTDN_REASON_MAJOR_OTHER | SHTDN_REASON_MINOR_OTHER | SHTDN_REASON_FLAG_PLANNED;
    // InitiateSystemShutdownExW(machine, message, timeout, force_apps, reboot, reason)
    unsafe {
        InitiateSystemShutdownExW(
            None,
            PCWSTR::from_raw(msg.as_ptr()),
            delay_sec.min(u32::MAX as u64) as u32,
            TRUE,  // Force apps closed
            FALSE, // Shutdown, not reboot
            reason,
        )
    }
    .map_err(|e| format!("Failed to initiate system shutdown: {e}"))
}

#[tauri::command]
pub async fn trigger_system_stop(action_type: String, delay_sec: u64) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Foundation::BOOLEAN;
        use windows::Win32::System::Power::SetSuspendState;

        if let Err(e) = acquire_shutdown_privilege() {
            warn!("Could not acquire shutdown privilege: {}", e);
        }

        let hibernate = match action_type.as_str() {
            "Shutdown" => return initiate_shutdown(delay_sec),
            "Hibernate" => true,
            "Sleep" => false,
            other => return Err(format!("Invalid action type: {other}")),
        };

        // A UPS is about to run out: if the chosen suspend state is not available (disabled
        // hibernation, Modern Standby PC without S3) or fails, shut down instead of doing
        // nothing.
        let caps = power_capabilities();
        let available = if hibernate { caps.hibernate } else { caps.sleep };
        if available {
            // SetSuspendState takes BOOLEAN (u8): hibernate, force (ignored), disable wake events.
            if unsafe { SetSuspendState(BOOLEAN(hibernate as u8), BOOLEAN(0), BOOLEAN(0)) }.as_bool() {
                return Ok(());
            }
            error!("{action_type} failed; falling back to shutdown");
        } else {
            warn!("{action_type} is not available on this PC; falling back to shutdown");
        }
        initiate_shutdown(delay_sec)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (action_type, delay_sec);
        Err("Offline actions only supported on Windows".to_string())
    }
}

#[tauri::command]
pub async fn abort_system_stop(
    app: AppHandle,
    shutdown_state: State<'_, ShutdownState>,
) -> Result<(), String> {
    {
        let mut guard = shutdown_state.0.lock().await;
        if guard.tracker.cancel() {
            info!("User requested shutdown abort.");
            // Emitted under the lock so that it cannot interleave with the poller's events.
            let _ = app.emit("shutdown-cancelled", ());
        }
    }

    #[cfg(target_os = "windows")]
    {
        use windows::Win32::System::Shutdown::AbortSystemShutdownW;

        unsafe {
            let _ = AbortSystemShutdownW(None);
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn scan_nut_network(subnet_prefix: String) -> Result<Vec<String>, String> {
    use futures::stream::{self, StreamExt};
    use std::time::Duration;
    use tokio::net::TcpStream;

    let port = 3493;
    // Limit concurrent scans to 20 to avoid firewall/OS resource issues
    const CONCURRENCY_LIMIT: usize = 20;
    const TIMEOUT_MS: u64 = 400; // Slightly increased timeout for reliability

    // Create a stream of IPs from 1 to 254
    let ips = stream::iter(1..=254).map(|i| format!("{}.{}", subnet_prefix, i));

    // Process the stream with bounded concurrency
    let discovered: Vec<String> = ips
        .map(|ip| async move {
            let addr = format!("{}:{}", ip, port);
            match tokio::time::timeout(Duration::from_millis(TIMEOUT_MS), TcpStream::connect(addr))
                .await
            {
                Ok(Ok(_)) => Some(ip),
                _ => None,
            }
        })
        .buffer_unordered(CONCURRENCY_LIMIT)
        .filter_map(|res| async move { res }) // Filter out Nones
        .collect()
        .await;

    // Sort IP addresses for nicer UI display (string sort is okay-ish for IPs, but numeric is better)
    // For simplicity, we just return the vector, React can sort or we sort lexically.
    // Let's do a simple lexical sort here.
    let mut final_list = discovered;
    final_list.sort_by(|a, b| {
        let a_parts: Vec<u8> = a.split('.').filter_map(|s| s.parse().ok()).collect();
        let b_parts: Vec<u8> = b.split('.').filter_map(|s| s.parse().ok()).collect();
        a_parts.cmp(&b_parts)
    });

    Ok(final_list)
}

#[tauri::command]
pub async fn list_ups_on_server(host: String, port: u16) -> Result<Vec<String>, String> {
    let mut client = NutClient::new(NutConfig {
        host: host.clone(),
        port,
        username: None,
        password: None,
    });

    match client.connect().await {
        Ok(_) => {
            let result = client.list_ups_names().await;
            let _ = client.disconnect().await;
            match result {
                Ok(names) => Ok(names),
                Err(e) => Err(format!("Failed to list UPS: {e}")),
            }
        }
        Err(e) => Err(format!("Failed to connect to {host}:{port}: {e}")),
    }
}

#[tauri::command]
pub async fn list_ups_commands(
    state: State<'_, NutState>,
    ups_name: String,
) -> Result<Vec<String>, String> {
    let mut state_val = state.0.lock().await;
    if let Some(client) = state_val.as_mut() {
        match client.list_ups_commands(&ups_name).await {
            Ok(cmds) => Ok(cmds),
            Err(e) => Err(format!("Failed to list commands: {e}")),
        }
    } else {
        Err("Not connected".to_string())
    }
}

#[tauri::command]
pub async fn run_ups_command(
    state: State<'_, NutState>,
    ups_name: String,
    command: String,
) -> Result<(), String> {
    let mut state_val = state.0.lock().await;
    if let Some(client) = state_val.as_mut() {
        match client.run_instant_cmd(&ups_name, &command).await {
            Ok(_) => Ok(()),
            Err(e) => Err(format!("Command failed: {e}")),
        }
    } else {
        Err("Not connected".to_string())
    }
}

#[tauri::command]
pub async fn get_chart_data(
    db_state: State<'_, DbState>,
    time_range: String,
) -> Result<Vec<crate::db::HistoryEntry>, String> {
    let hours = match time_range.as_str() {
        "1y" => 24 * 365,
        "30d" => 24 * 30,
        "7d" => 24 * 7,
        "24h" => 24,
        "12h" => 12,
        "6h" => 6,
        "1h" => 1,
        _ => 24,
    };

    let guard = db_state.0.lock().await;
    if let Some(db) = guard.as_ref() {
        db.get_history(hours).map_err(|e| e.to_string())
    } else {
        Err("Database not initialized".to_string())
    }
}

#[tauri::command]
pub async fn get_history_stats(
    db_state: State<'_, DbState>,
    time_range: String,
) -> Result<crate::db::HistoryStats, String> {
    let hours = match time_range.as_str() {
        "1y" => 24 * 365,
        "30d" => 24 * 30,
        "7d" => 24 * 7,
        "24h" => 24,
        "12h" => 12,
        "6h" => 6,
        "1h" => 1,
        _ => 24,
    };

    let guard = db_state.0.lock().await;
    if let Some(db) = guard.as_ref() {
        db.get_history_stats(hours).map_err(|e| e.to_string())
    } else {
        Err("Database not initialized".to_string())
    }
}

#[tauri::command]
pub async fn clean_history_data(db_state: State<'_, DbState>) -> Result<usize, String> {
    let guard = db_state.0.lock().await;
    if let Some(db) = guard.as_ref() {
        db.cleanup_history().map_err(|e| e.to_string())
    } else {
        Err("Database not initialized".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::ConnectOrder;

    #[test]
    fn an_older_connect_attempt_does_not_store() {
        let order = ConnectOrder::default();
        let older = order.start();
        let newer = order.start();
        let mut slot = None;
        // The older attempt finishes first, then again after the newer one.
        assert_eq!(order.store(older, &mut slot, "older"), Err("older"));
        assert_eq!(slot, None);
        assert_eq!(order.store(newer, &mut slot, "newer"), Ok(()));
        assert_eq!(order.store(older, &mut slot, "older"), Err("older"));
        assert_eq!(slot, Some("newer"));
    }
}

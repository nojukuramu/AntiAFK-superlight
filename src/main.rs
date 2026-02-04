#![windows_subsystem = "windows"]
mod config;

use crate::config::{load_config, save_config, Config};
use auto_launch::AutoLaunchBuilder;
use enigo::{Enigo, MouseControllable};
use rand::Rng;
use windows::Win32::System::Power::{SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED};
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows::Win32::System::Threading::CreateMutexW;
use windows::core::w;
use rdev::{listen, EventType};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicI32, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tray_icon::{
    menu::{Menu, MenuItem},
    TrayIconBuilder,
};

static IS_ENABLED: AtomicBool = AtomicBool::new(true);

// Track last user input time (unix millis)
static LAST_INPUT_TIME: AtomicU64 = AtomicU64::new(0);
// Track where our bot last moved the mouse to (to filter self-events)
static BOT_LAST_X: AtomicI32 = AtomicI32::new(-1);
static BOT_LAST_Y: AtomicI32 = AtomicI32::new(-1);

fn current_millis() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64
}

fn main() {
    unsafe {
        let mutex_name = w!("AntiAFK_Instance_Mutex");
        // Try to create a named mutex.
        // If it already exists, CreateMutexW returns a handle but GetLastError will be ERROR_ALREADY_EXISTS.
        let handle = CreateMutexW(None, true, mutex_name);
        
        if let Ok(_) = handle {
            if let Err(error) = GetLastError() {
                if error.code() == ERROR_ALREADY_EXISTS.to_hresult() {
                    eprintln!("AntiAFK is already running!");
                    return;
                }
            }
        } else {
             eprintln!("Failed to create single-instance mutex.");
             return;
        }
        // Handle is leaked intentionally to keep the mutex alive until process exit.
    }

    let mut config = load_config();
    setup_auto_launch(&config);
    
    unsafe {
        // This tells Windows: "I am watching a movie/presenting, do not sleep or screensaver."
        SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED);
    }
    
    // Initialize last input
    LAST_INPUT_TIME.store(current_millis(), Ordering::Relaxed);

    // Mouse movement / Logic thread
    let move_config = config.clone();
    thread::spawn(move || {
        let mut enigo = Enigo::new();
        let mut rng = rand::thread_rng();

        println!("Anti-AFK Logic started. Idle threshold: {}s", move_config.idle_threshold_secs);

        loop {
            // Check if globally enabled
            if IS_ENABLED.load(Ordering::Relaxed) {
                let now = current_millis();
                let last = LAST_INPUT_TIME.load(Ordering::Relaxed);
                
                if now > last + (move_config.idle_threshold_secs * 1000) {
                    // We are IDLE! perform continuous movement
                    
                    // 1. Move
                    let dx = rng.gen_range(-move_config.movement_range..=move_config.movement_range);
                    let dy = rng.gen_range(-move_config.movement_range..=move_config.movement_range);
                    
                    enigo.mouse_move_relative(dx, dy);
                    
                    // 2. Update our known bot position so listener doesn't reset idle
                    let (cur_x, cur_y) = enigo.mouse_location();
                    BOT_LAST_X.store(cur_x, Ordering::Relaxed);
                    BOT_LAST_Y.store(cur_y, Ordering::Relaxed);
                    
                    // 3. Jitter back (optional, feels human) or just wait
                    thread::sleep(Duration::from_millis(50));
                    
                    // Check if input happened during sleep
                    if LAST_INPUT_TIME.load(Ordering::Relaxed) > last {
                        // User input detected! Stop immediately and loop will wait again
                        continue;
                    }

                    // Continue "Human" continuous movement
                    // We sleep a bit to not go crazy speed, but "Continuous" implies consistently moving
                    thread::sleep(Duration::from_millis(50)); 
                } else {
                    // Not idle yet, wait
                    thread::sleep(Duration::from_millis(100));
                }
            } else {
                // Not enabled
                thread::sleep(Duration::from_millis(1000));
            }
        }
    });

    // Keyboard/Mouse listener thread
    thread::spawn(move || {
        if let Err(error) = listen(move |event| {
            let now = current_millis();
            let mut is_user_input = false;

            match event.event_type {
                EventType::KeyPress(_) | EventType::KeyRelease(_) => {
                    is_user_input = true;
                }
                EventType::ButtonPress(_) | EventType::ButtonRelease(_) | EventType::Wheel { .. } => {
                    is_user_input = true;
                }
                EventType::MouseMove { x, y } => {
                    // We need to filter out our own movements
                    let bx = BOT_LAST_X.load(Ordering::Relaxed);
                    let by = BOT_LAST_Y.load(Ordering::Relaxed);
                    
                    // Simple distance check. If the mouse is FAR from where the bot last put it, it's the user.
                    // Or if we haven't bot-moved recently.
                    
                    // Tolerance (pixels)
                    let tolerance = 5;
                    
                    if (x as i32 - bx).abs() > tolerance || (y as i32 - by).abs() > tolerance {
                        is_user_input = true;
                    }
                }
                _ => {}
            }

            if is_user_input {
                LAST_INPUT_TIME.store(now, Ordering::Relaxed);
            }
        }) {
            eprintln!("Error listening to keys: {:?}", error);
        }
    });

    // Tray Menu
    let event_loop = EventLoopBuilder::new().build();
    let tray_menu = Menu::new();
    let status_item = MenuItem::new("System: ENABLED", false, None);
    let idle_status = MenuItem::new("State: Monitoring", false, None);
    let toggle_item = MenuItem::new("Toggle System", true, None);
    let auto_run_item = MenuItem::new(format!("Auto-run: {}", if config.auto_run { "On" } else { "Off" }), true, None);
    let quit_item = MenuItem::new("Quit", true, None);
    
    tray_menu.append_items(&[
        &status_item, 
        &idle_status,
        &MenuItem::new("", false, None), 
        &toggle_item, 
        &auto_run_item,
        &MenuItem::new("", false, None), 
        &quit_item
    ]).ok();

    println!("Anti-AFK started. SYSTEM ENABLED. Will activate after {}s idle.", config.idle_threshold_secs);
    let icon = load_icon();
    let mut tray_icon = TrayIconBuilder::new() // Removed _ prefix, made mutable
        .with_menu(Box::new(tray_menu))
        .with_tooltip("Anti-AFK")
        .with_icon(icon) 
        .build()
        .unwrap();

    let menu_channel = tray_icon::menu::MenuEvent::receiver();
    let mut last_log_time = 0u64;

    event_loop.run(move |_event, _, control_flow| {
        *control_flow = ControlFlow::WaitUntil(std::time::Instant::now() + Duration::from_millis(200));

        // Update status text
        let enabled = IS_ENABLED.load(Ordering::Relaxed);
        status_item.set_text(if enabled { "System: ENABLED" } else { "System: DISABLED" });
        
        if enabled {
            let last = LAST_INPUT_TIME.load(Ordering::Relaxed);
            let now = current_millis();
            let idle_duration = (now as i64 - last as i64) / 1000;
            
            if now > last + (config.idle_threshold_secs * 1000) {
                let status = "State: ACTIVE (Moving)";
                idle_status.set_text(status);
                tray_icon.set_tooltip(Some(format!("Anti-AFK: ACTIVE\n{}", status))).ok();
            } else {
                let remaining = (config.idle_threshold_secs as i64 - idle_duration).max(0);
                idle_status.set_text(format!("State: Idle in {}s", remaining));
                tray_icon.set_tooltip(Some(format!("Anti-AFK: Idle\nAuto-move in {}s", remaining))).ok();

                // Log to terminal every 5 seconds so user sees it working
                if now - last_log_time > 5000 {
                    println!("User Idle for {}s... (Active in {}s)", idle_duration, remaining);
                    last_log_time = now;
                }
            }
        } else {
            let status = "State: Off";
            idle_status.set_text(status);
            tray_icon.set_tooltip(Some(format!("Anti-AFK: {}", status))).ok();
        }

        if let Ok(event) = menu_channel.try_recv() {
            if event.id == quit_item.id() {
                *control_flow = ControlFlow::Exit;
            } else if event.id == toggle_item.id() {
                let new_state = !IS_ENABLED.load(Ordering::Relaxed);
                IS_ENABLED.store(new_state, Ordering::Relaxed);
                println!("Anti-AFK toggled via tray: {}", if new_state { "ENABLED" } else { "DISABLED" });
                LAST_INPUT_TIME.store(current_millis(), Ordering::Relaxed);
            } else if event.id == auto_run_item.id() {
                config.auto_run = !config.auto_run;
                setup_auto_launch(&config);
                save_config(&config);
                auto_run_item.set_text(format!("Auto-run: {}", if config.auto_run { "On" } else { "Off" }));
            }
        }
    });
}

fn load_icon() -> tray_icon::Icon {
    // Green circle for icon
    let mut icon_rgba = Vec::with_capacity(32 * 32 * 4);
    for y in 0..32 {
        for x in 0..32 {
            let dx = x as i32 - 16;
            let dy = y as i32 - 16;
            if dx * dx + dy * dy < 14 * 14 {
                icon_rgba.extend_from_slice(&[0, 200, 0, 255]); // Green
            } else {
                icon_rgba.extend_from_slice(&[0, 0, 0, 0]); // Transparent
            }
        }
    }
    tray_icon::Icon::from_rgba(icon_rgba, 32, 32).expect("Failed to create icon")
}

fn setup_auto_launch(config: &Config) {
    if let Ok(app_path) = std::env::current_exe() {
        if let Ok(auto) = AutoLaunchBuilder::new()
            .set_app_name("AntiAFK")
            .set_app_path(app_path.to_str().unwrap())
            .set_use_launch_agent(true)
            .build()
        {
            if config.auto_run {
                auto.enable().ok();
            } else {
                auto.disable().ok();
            }
        }
    }
}

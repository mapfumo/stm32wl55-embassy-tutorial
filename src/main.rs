//! # Embassy STM32WL55 Learning Project
//!
//! This program demonstrates core Embassy patterns for embedded Rust:
//!
//! - **Async tasks**: Lightweight concurrent functions that yield at `.await` points
//! - **Channels**: Type-safe message passing between tasks
//! - **Mutex**: Shared state protection without async locking
//! - **select()**: Racing multiple futures (timeout vs event)
//! - **EXTI**: Hardware interrupt-driven I/O (no polling)
//!
//! ## Hardware: NUCLEO-WL55JC1
//!
//! | Component   | Pin  | Description                    |
//! |-------------|------|--------------------------------|
//! | LED1 Blue   | PB15 | Heartbeat (blinks every 2s)    |
//! | LED2 Green  | PB9  | Short press indicator          |
//! | LED3 Red    | PB11 | Long press indicator           |
//! | Button B2   | PA1  | User input (active-low)        |
//! | USART2 TX   | PA2  | Serial output                  |
//! | USART2 RX   | PA3  | Serial input                   |

#![no_std] // No standard library - we're on bare metal.
#![no_main] // No main() from the runtime - Embassy provides the entry point.

// =============================================================================
// IMPORTS
// =============================================================================

// Logging: defmt provides compact, fast logging over RTT (Real-Time Transfer).
// The `as _` imports are "used" imports - they set up global state without naming.
use defmt::info;
use defmt_rtt as _; // Links the defmt logger to RTT transport.
use panic_probe as _; // Panic handler that logs via defmt before halting.

// Core library: RefCell allows interior mutability for our shared state.
use core::cell::RefCell;

// Embassy runtime: The async executor that runs our tasks cooperatively.
use embassy_executor::Spawner;

// Embassy futures: select() races two futures, returning whichever completes first.
use embassy_futures::select::{select, Either};

// Embassy synchronization primitives:
// - Channel: async multi-producer single-consumer queue for message passing
// - Mutex: protects shared data; uses critical sections (disables interrupts briefly)
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::channel::Channel;

// Embassy time: async-friendly delays and timestamps.
use embassy_time::{Duration, Instant, Timer};

// Embassy STM32 HAL (Hardware Abstraction Layer):
use embassy_stm32::bind_interrupts;
use embassy_stm32::exti::ExtiInput; // External interrupt input for buttons.
use embassy_stm32::gpio::{Input, Level, Output, Pull, Speed};
use embassy_stm32::peripherals::{DMA1_CH1, DMA1_CH2, PA1, PB9, PB11, PB15, USART2};
use embassy_stm32::rcc::{AHBPrescaler, APBPrescaler, ClockSrc, MSIRange};
use embassy_stm32::usart::{Config as UartConfig, Uart};

// =============================================================================
// INTERRUPT BINDINGS
// =============================================================================

// This macro connects hardware interrupts to Embassy's async drivers.
// When USART2 fires an interrupt, Embassy's handler processes it and wakes
// any task awaiting UART data.
bind_interrupts!(struct Irqs {
    USART2 => embassy_stm32::usart::InterruptHandler<USART2>;
});

// =============================================================================
// INTER-TASK COMMUNICATION
// =============================================================================

// Channel<RawMutex, Type, Capacity>:
// - RawMutex: How to protect the queue (CriticalSectionRawMutex = disable interrupts)
// - Type: What data flows through (bool, enum, struct, etc.)
// - Capacity: How many messages can queue before send() blocks

/// Carries debounced button state: true = pressed, false = released.
static BUTTON_EVENTS: Channel<CriticalSectionRawMutex, bool, 4> = Channel::new();

/// Carries classified press type for LED feedback.
#[derive(Clone, Copy)]
enum PressType {
    Short, // Released before timeout
    Long,  // Held past timeout
}
static PRESS_TYPE: Channel<CriticalSectionRawMutex, PressType, 4> = Channel::new();

// =============================================================================
// SHARED STATE (MUTEX PATTERN)
// =============================================================================

// Mutex<RawMutex, RefCell<T>>:
// - The Mutex ensures only one task accesses the data at a time
// - RefCell provides interior mutability (needed because static = immutable binding)
// - lock(|inner| ...) runs the closure with interrupts disabled (brief critical section)

/// Tracks how many short and long presses have occurred.
struct PressStats {
    short_presses: u32,
    long_presses: u32,
}

/// Global press counter, accessible from any task via PRESS_STATS.lock(|s| ...).
static PRESS_STATS: Mutex<CriticalSectionRawMutex, RefCell<PressStats>> =
    Mutex::new(RefCell::new(PressStats {
        short_presses: 0,
        long_presses: 0,
    }));

// =============================================================================
// TASKS
// =============================================================================
//
// Embassy tasks are async functions marked with #[embassy_executor::task].
// They run cooperatively: only one task executes at a time, yielding at .await.
// If you block without await (e.g., busy-loop), ALL other tasks stop.
//
// Tasks must return `!` (never type) - they run forever in embedded systems.

/// Heartbeat task: Blinks the blue LED every 2 seconds.
///
/// Demonstrates the basic Embassy pattern:
/// 1. Do something (toggle LED)
/// 2. Await a timer (yields control to other tasks)
/// 3. Repeat forever
#[embassy_executor::task]
async fn blink_blue(mut led: Output<'static, PB15>) -> ! {
    loop {
        led.toggle();
        // Timer::after() creates a future that completes after the duration.
        // .await suspends this task; the executor runs other tasks until the timer fires.
        Timer::after(Duration::from_secs(2)).await;
    }
}

/// Button debounce task: Converts noisy hardware edges into clean press/release events.
///
/// Mechanical buttons "bounce" - a single press can generate multiple edges.
/// This task:
/// 1. Waits for any edge (rising or falling) via EXTI - no polling, CPU sleeps
/// 2. Waits 20ms for bouncing to settle
/// 3. Reads the stable state and sends it if changed
#[embassy_executor::task]
async fn button_debounce(mut button: ExtiInput<'static, PA1>) -> ! {
    // Send initial state so press_classifier knows where we start.
    let mut last = button.is_low(); // true = pressed (active-low with pull-up)
    BUTTON_EVENTS.send(last).await;

    loop {
        // wait_for_any_edge() suspends until the pin changes state.
        // This is interrupt-driven: CPU can sleep, wakes on EXTI interrupt.
        button.wait_for_any_edge().await;

        // Debounce delay: wait for mechanical bouncing to settle.
        Timer::after(Duration::from_millis(20)).await;

        // Read the now-stable state.
        let now = button.is_low();
        if now != last {
            last = now;
            // send() queues the message. If the channel is full, it waits.
            BUTTON_EVENTS.send(now).await;
        }
    }
}

/// Press classifier task: Distinguishes short presses from long presses.
///
/// Demonstrates `select()` - racing two futures:
/// - Future A: Wait for button release (BUTTON_EVENTS.receive())
/// - Future B: Wait for 1-second timeout (Timer::after())
///
/// Whichever completes first determines the press type:
/// - Release first → short press
/// - Timeout first → long press (button still held)
#[embassy_executor::task]
async fn press_classifier() -> ! {
    loop {
        // Wait for a press event (true = button pressed).
        let pressed = BUTTON_EVENTS.receive().await;
        if !pressed {
            continue; // Ignore spurious release events at startup.
        }

        let press_start = Instant::now();

        // select() races two futures and returns which one completed first.
        // The other future is dropped (cancelled).
        match select(
            BUTTON_EVENTS.receive(),          // Waits for release (false)
            Timer::after(Duration::from_secs(1)), // 1-second timeout
        )
        .await
        {
            Either::First(false) => {
                // Button was released before timeout = SHORT PRESS.
                // Update shared counter (lock briefly disables interrupts).
                PRESS_STATS.lock(|s| s.borrow_mut().short_presses += 1);
                // Notify LED feedback task.
                PRESS_TYPE.send(PressType::Short).await;
                let duration = Instant::now().duration_since(press_start).as_millis();
                info!("SHORT press ({}ms held)", duration);
            }
            Either::First(true) => {
                // Got another press event? Shouldn't happen, ignore.
            }
            Either::Second(_) => {
                // Timeout fired before release = LONG PRESS.
                PRESS_STATS.lock(|s| s.borrow_mut().long_presses += 1);
                PRESS_TYPE.send(PressType::Long).await;
                info!("LONG press (>1s)");
                // Button is still held - wait for release before accepting new presses.
                // This drains the release event that will come later.
                while BUTTON_EVENTS.receive().await {}
            }
        }

        // Log cumulative statistics.
        PRESS_STATS.lock(|s| {
            let stats = s.borrow();
            info!(
                "Stats: {} short, {} long presses",
                stats.short_presses, stats.long_presses
            );
        });
    }
}

/// LED feedback task: Visual indication of press type.
///
/// - Short press → green LED blinks once
/// - Long press → red LED blinks once
///
/// Demonstrates receiving a typed enum over a Channel.
#[embassy_executor::task]
async fn led_feedback_task(mut green: Output<'static, PB9>, mut red: Output<'static, PB11>) -> ! {
    loop {
        // receive() suspends until a message arrives.
        match PRESS_TYPE.receive().await {
            PressType::Short => {
                green.set_high();
                Timer::after(Duration::from_millis(100)).await;
                green.set_low();
            }
            PressType::Long => {
                red.set_high();
                Timer::after(Duration::from_millis(100)).await;
                red.set_low();
            }
        }
    }
}

/// UART echo task: Receives bytes and sends them back.
///
/// Demonstrates async UART with DMA:
/// - read_until_idle() waits for data, returns when line goes idle
/// - write() sends data back
/// - Both are interrupt/DMA-driven, no busy waiting
#[embassy_executor::task]
async fn uart_echo_task(mut uart: Uart<'static, USART2, DMA1_CH1, DMA1_CH2>) -> ! {
    let mut buf = [0u8; 64];

    info!(
        "t={}ms uart ready (USART2, RX=PA3, TX=PA2)",
        Instant::now().as_millis()
    );

    loop {
        // read_until_idle() fills buffer until the line is idle (gap between bytes).
        // This is DMA-driven: CPU is free while data transfers.
        match uart.read_until_idle(&mut buf).await {
            Ok(n) if n > 0 => {
                // Echo received bytes back.
                let _ = uart.write(&buf[..n]).await;
                info!("t={}ms uart rx {} bytes", Instant::now().as_millis(), n);
            }
            Ok(_) => {} // Zero bytes, ignore.
            Err(err) => {
                info!("t={}ms uart err {:?}", Instant::now().as_millis(), err);
                Timer::after(Duration::from_millis(100)).await;
            }
        }
    }
}

// =============================================================================
// MAIN ENTRY POINT
// =============================================================================

/// Embassy entry point: Initializes hardware and spawns all tasks.
///
/// The #[embassy_executor::main] macro:
/// 1. Creates the async executor
/// 2. Runs this function as the first task
/// 3. Provides a `Spawner` to launch other tasks
#[embassy_executor::main]
async fn main(spawner: Spawner) -> ! {
    // -------------------------------------------------------------------------
    // Clock Configuration
    // -------------------------------------------------------------------------
    // STM32WL55 boots with MSI (Multi-Speed Internal) oscillator.
    // We explicitly configure it here for tutorial clarity.
    let mut config = embassy_stm32::Config::default();
    config.rcc.msi = Some(MSIRange::RANGE4M); // 4 MHz MSI
    config.rcc.mux = ClockSrc::MSI; // Use MSI as system clock
    config.rcc.ahb_pre = AHBPrescaler::DIV1; // AHB = system clock
    config.rcc.apb1_pre = APBPrescaler::DIV1; // APB1 = AHB
    config.rcc.apb2_pre = APBPrescaler::DIV1; // APB2 = AHB

    // embassy_stm32::init() returns a struct containing all peripherals.
    // Each peripheral is a type-safe handle - you can't use the wrong pin.
    let p = embassy_stm32::init(config);

    // -------------------------------------------------------------------------
    // GPIO Setup
    // -------------------------------------------------------------------------
    // Output::new(pin, initial_level, speed)
    // - Level::Low = LED off (active-high LEDs)
    // - Speed::Low = slower edge rate, less EMI

    let blue_led = Output::new(p.PB15, Level::Low, Speed::Low); // LED1: Heartbeat
    let green_led = Output::new(p.PB9, Level::Low, Speed::Low); // LED2: Short press
    let red_led = Output::new(p.PB11, Level::Low, Speed::Low); // LED3: Long press

    // Input::new(pin, pull) configures the pin as input with pull-up/down.
    // Button is active-low: pressed = connected to GND, released = pulled high.
    let button = Input::new(p.PA1, Pull::Up);
    // ExtiInput wraps the input to enable interrupt-driven edge detection.
    let button = ExtiInput::new(button, p.EXTI1);

    // -------------------------------------------------------------------------
    // UART Setup
    // -------------------------------------------------------------------------
    // Uart::new(peripheral, rx_pin, tx_pin, irqs, rx_dma, tx_dma, config)
    // DMA channels enable async read/write without CPU busy-waiting.
    let mut uart_cfg = UartConfig::default();
    uart_cfg.baudrate = 115_200;
    let uart = Uart::new(
        p.USART2,
        p.PA3,     // RX pin
        p.PA2,     // TX pin
        Irqs,      // Interrupt handler binding
        p.DMA1_CH1, // RX DMA channel
        p.DMA1_CH2, // TX DMA channel
        uart_cfg,
    )
    .unwrap();

    // -------------------------------------------------------------------------
    // Spawn Tasks
    // -------------------------------------------------------------------------
    // spawner.spawn() launches a task. The task runs concurrently with others.
    // .ok() ignores the Result - spawning the same task twice would fail.

    spawner.spawn(blink_blue(blue_led)).ok(); // Heartbeat
    spawner.spawn(button_debounce(button)).ok(); // Debounce → BUTTON_EVENTS
    spawner.spawn(press_classifier()).ok(); // BUTTON_EVENTS → classify → PRESS_TYPE
    spawner.spawn(led_feedback_task(green_led, red_led)).ok(); // PRESS_TYPE → LEDs
    spawner.spawn(uart_echo_task(uart)).ok(); // UART echo

    info!("t={}ms init done", Instant::now().as_millis());

    // -------------------------------------------------------------------------
    // Main Loop
    // -------------------------------------------------------------------------
    // All work happens in spawned tasks. Main just needs to not return.
    // We await a long timer to keep the task alive without busy-waiting.
    loop {
        Timer::after(Duration::from_secs(60)).await;
    }
}

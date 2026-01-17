# Embassy STM32WL55 Learning Project

![Embassy STM32WL55 Learning Project](embassy.png)

A beginner-friendly Embassy tutorial for the NUCLEO-WL55JC1 board (STM32WL55JC, Cortex-M4 core).

This project teaches core embedded Rust patterns through hands-on examples.

## What You'll Learn

| Concept | How It's Demonstrated |
|---------|----------------------|
| Async tasks | LED blink, button handling, UART - all run concurrently |
| Channels | Tasks communicate via typed message queues |
| Mutex | Shared press counter accessible from multiple tasks |
| select() | Racing futures for short-press vs long-press detection |
| EXTI | Interrupt-driven button input (no polling) |
| DMA | Async UART transfers without CPU busy-waiting |

## Hardware

**Board**: [NUCLEO-WL55JC1](https://www.st.com/en/evaluation-tools/nucleo-wl55jc.html)

### Pin Mapping

| Component | Pin | Function in This Project |
|-----------|-----|--------------------------|
| LED1 | PB15 | Blue - Heartbeat (blinks every 2s) |
| LED2 | PB9 | Green - Short press indicator |
| LED3 | PB11 | Red - Long press indicator |
| Button B2 | PA1 | User input (active-low with pull-up) |
| USART2 TX | PA2 | Serial output (115200 baud) |
| USART2 RX | PA3 | Serial input |

> **Note**: B1 (PA0) and B3 (PC6) are routed to the Cortex-M0+ core, not the M4 we're using.

## Quick Start

### Prerequisites

```bash
# Install Rust target for Cortex-M4 with hardware FPU
rustup target add thumbv7em-none-eabihf

# Install probe-rs for flashing and debugging
cargo install probe-rs-tools
```

### Build and Flash

```bash
# Build release (recommended for smaller binary)
cargo build --release

# Flash and run with live RTT logging
probe-rs run --chip STM32WL55JCIx target/thumbv7em-none-eabihf/release/o1-embassy
```

### Expected Behavior

1. **Blue LED** blinks every 2 seconds (heartbeat - confirms code is running)
2. **Quick tap B2** → Green LED blinks, log shows "SHORT press (Xms held)"
3. **Hold B2 > 1 second** → Red LED blinks, log shows "LONG press (>1s)"
4. **Send bytes via UART** → They echo back

### Example RTT Output

```text
[INFO ] t=0ms init done
[INFO ] t=1ms uart ready (USART2, RX=PA3, TX=PA2)
[INFO ] SHORT press (234ms held)
[INFO ] Stats: 1 short, 0 long presses
[INFO ] LONG press (>1s)
[INFO ] Stats: 1 short, 1 long presses
```

## Project Structure

```
.
├── src/main.rs          # All application code (heavily commented)
├── Cargo.toml           # Dependencies and features
├── .cargo/config.toml   # Build target, linker scripts, probe-rs runner
├── memory.x             # Flash/RAM layout for linker
├── NOTES.md             # Hardware reference and troubleshooting
└── CLAUDE.md            # AI assistant context
```

## How Embassy Works

Embassy is a **cooperative async runtime** for microcontrollers. Key concepts:

### Tasks

```rust
#[embassy_executor::task]
async fn my_task() -> ! {
    loop {
        do_something();
        Timer::after(Duration::from_secs(1)).await;  // Yields here
    }
}
```

- Tasks are async functions that run "forever" (return `!`)
- They yield control at `.await` points
- **If you block without await, ALL other tasks stop** (cooperative, not preemptive)

### Data Flow in This Project

```
┌─────────────────┐     BUTTON_EVENTS      ┌──────────────────┐
│ button_debounce │ ───── Channel<bool> ──→│ press_classifier │
└─────────────────┘                        └────────┬─────────┘
                                                    │
                                           ┌────────┴─────────┐
                                           │                  │
                                           ▼                  ▼
                                    PRESS_STATS         PRESS_TYPE
                                    (Mutex)         Channel<PressType>
                                                          │
                                                          ▼
                                               ┌──────────────────┐
                                               │ led_feedback_task│
                                               └──────────────────┘
```

## Key Dependencies

| Crate | Purpose |
|-------|---------|
| `embassy-executor` | Async runtime and task spawning |
| `embassy-stm32` | STM32 HAL with async drivers |
| `embassy-time` | Async timers and delays |
| `embassy-sync` | Channels and Mutex for task communication |
| `embassy-futures` | `select()` for racing futures |
| `defmt` + `defmt-rtt` | Compact logging over RTT |

## Common Issues

| Error | Cause | Fix |
|-------|-------|-----|
| `memory.x: region 'FLASH' already defined` | Two memory scripts linked | Remove `-Tmemory.x` from config; `embassy-stm32` `memory-x` feature provides it |
| `undefined symbol: _critical_section_*` | Missing critical section impl | Add `critical-section-single-core` feature to `cortex-m` |
| `defmt frame-index` errors | Version mismatch | Pin `defmt = "=0.3.5"` to match probe-rs |
| Async UART doesn't compile | Missing DMA | Pass DMA channels to `Uart::new()`, not `NoDma` |

## Next Steps

- **Change timing**: Modify blink periods or debounce delay in `src/main.rs`
- **Add sensors**: Read I2C/SPI sensors in a new task, share data via Channel
- **LoRa radio**: STM32WL55 has a Sub-GHz radio - add `embassy-lora` for LoRaWAN
- **Low power**: When `embassy-stm32` supports STM32WL low-power, add RTC-based sleep

## Resources

- [Embassy Book](https://embassy.dev/book/)
- [Embassy Examples](https://github.com/embassy-rs/embassy/tree/main/examples)
- [STM32WL55 Reference Manual](https://www.st.com/resource/en/reference_manual/rm0453-stm32wl5x-advanced-armbased-32bit-mcus-with-subghz-radio-solution-stmicroelectronics.pdf)
- [NUCLEO-WL55JC1 User Manual](https://www.st.com/resource/en/user_manual/um2592-stm32wl-nucleo64-board-mb1389-stmicroelectronics.pdf)
